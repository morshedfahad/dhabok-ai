//! Two-step verification: time-based one-time passwords (TOTP, RFC 6238)
//! from an authenticator app, plus one-time recovery codes.
//!
//! - The TOTP secret is sealed with the master key and bound to the user ID
//!   (see `infrastructure::crypto`). It is shown once, at enrollment.
//! - A code is accepted for the current 30-second step and one step either
//!   side (clock drift). Each step can be used once: the newest step used is
//!   stored, and an update only succeeds for a later step, so two requests
//!   racing with the same code can't both win.
//! - Ten recovery codes are issued at confirmation. Only their SHA-256
//!   hashes are stored, and each works once.
//! - A successful check marks the *session* as verified (`mfa_verified_at`);
//!   a new sign-in starts unverified.

use hmac::{Hmac, KeyInit as _, Mac as _};
use infrastructure::crypto::SecretBox;
use sha1::Sha1;
use sha2::{Digest as _, Sha256};
use sqlx::{PgPool, Row as _};
use subtle::ConstantTimeEq as _;
use uuid::Uuid;

use crate::error::IdentityError;
use crate::security::{self, ClientInfo};

/// Seconds per TOTP step.
pub const STEP_SECS: u64 = 30;
/// Digits in a TOTP code.
pub const DIGITS: u32 = 6;
/// Recovery codes issued at once.
pub const RECOVERY_CODES: usize = 10;
const SECRET_BYTES: usize = 20;
const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

pub mod actions {
    pub const ENROLL_STARTED: &str = "mfa.enroll_started";
    pub const ENROLLED: &str = "mfa.enrolled";
    pub const VERIFIED: &str = "mfa.verified";
    pub const RECOVERY_CODE_USED: &str = "mfa.recovery_code_used";
    pub const FAILED: &str = "mfa.failed";
    pub const DISABLED: &str = "mfa.disabled";
}

// ---------- pure helpers ----------

/// RFC 4648 base32 without padding (the form authenticator apps expect).
#[must_use]
pub fn base32_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let mut buffer: u32 = 0;
    let mut bits = 0;
    for &b in bytes {
        buffer = (buffer << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(BASE32[((buffer >> bits) & 31) as usize]));
        }
    }
    if bits > 0 {
        out.push(char::from(BASE32[((buffer << (5 - bits)) & 31) as usize]));
    }
    out
}

/// Decodes RFC 4648 base32 (no padding, case-insensitive). `None` on bad input.
#[must_use]
pub fn base32_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 5 / 8);
    let mut buffer: u32 = 0;
    let mut bits = 0;
    for c in text.bytes().map(|b| b.to_ascii_uppercase()) {
        let value = BASE32.iter().position(|&x| x == c)?;
        buffer = (buffer << 5) | u32::try_from(value).ok()?;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((buffer >> bits) & 0xff).ok()?);
        }
    }
    Some(out)
}

/// The TOTP code for one time step (RFC 6238 with HMAC-SHA1, 6 digits).
#[must_use]
pub fn code_at(secret: &[u8], step: u64) -> u32 {
    let Ok(mut mac) = Hmac::<Sha1>::new_from_slice(secret) else {
        return u32::MAX; // HMAC accepts any key length; never reached.
    };
    mac.update(&step.to_be_bytes());
    let digest = mac.finalize().into_bytes();
    let offset = usize::from(digest[19] & 0x0f);
    let value = u32::from_be_bytes([
        digest[offset] & 0x7f,
        digest[offset + 1],
        digest[offset + 2],
        digest[offset + 3],
    ]);
    value % 10_u32.pow(DIGITS)
}

/// The time step for a Unix time in seconds.
#[must_use]
pub const fn step_at(unix_secs: u64) -> u64 {
    unix_secs / STEP_SECS
}

/// The step (current ±1) whose code matches `code`, if any, newer than
/// `last_used_step`. Compares in constant time.
#[must_use]
pub fn matching_step(secret: &[u8], code: &str, now_step: u64, last_used_step: u64) -> Option<u64> {
    let code = normalize_totp(code)?;
    let mut found = None;
    for step in [now_step.saturating_sub(1), now_step, now_step + 1] {
        let expected = format!("{:0width$}", code_at(secret, step), width = DIGITS as usize);
        let hit: bool = expected.as_bytes().ct_eq(code.as_bytes()).into();
        if hit && step > last_used_step && found.is_none() {
            found = Some(step);
        }
    }
    found
}

fn normalize_totp(code: &str) -> Option<String> {
    let digits: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    (digits.len() == DIGITS as usize && digits.bytes().all(|b| b.is_ascii_digit()))
        .then_some(digits)
}

/// Recovery codes look like `abcd-efgh-ijkl` (60 bits of randomness).
fn new_recovery_code() -> String {
    let mut bytes = [0_u8; 8];
    rand::fill(&mut bytes);
    let s = base32_encode(&bytes).to_ascii_lowercase();
    format!("{}-{}-{}", &s[0..4], &s[4..8], &s[8..12])
}

fn normalize_recovery(code: &str) -> Option<String> {
    let s: String = code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    (s.len() == 12).then_some(s)
}

fn recovery_hash(code: &str) -> Option<Vec<u8>> {
    normalize_recovery(code).map(|s| Sha256::digest(s.as_bytes()).to_vec())
}

/// `otpauth://` link that authenticator apps read from a QR code.
#[must_use]
pub fn otpauth_uri(issuer: &str, account: &str, secret_b32: &str) -> String {
    let issuer_enc = percent_encode(issuer);
    format!(
        "otpauth://totp/{issuer_enc}:{}?secret={secret_b32}&issuer={issuer_enc}&algorithm=SHA1&digits={DIGITS}&period={STEP_SECS}",
        percent_encode(account)
    )
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~' | b'@') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn context(user_id: Uuid) -> String {
    format!("mfa_totp:{user_id}")
}

fn now_step() -> u64 {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    step_at(secs)
}

// ---------- database operations ----------

/// Two-step verification status for one user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MfaStatus {
    pub enrolled: bool,
    pub recovery_codes_left: i64,
}

/// A started enrollment: shown to the user once.
pub struct Enrollment {
    /// Base32 secret for manual entry.
    pub secret: String,
    /// `otpauth://` link for a QR code.
    pub otpauth_uri: String,
}

impl std::fmt::Debug for Enrollment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Enrollment([redacted])")
    }
}

/// Two-step verification operations.
#[derive(Clone, Debug)]
pub struct Mfa {
    pool: PgPool,
    secrets: SecretBox,
}

fn sealing_failed(_: infrastructure::crypto::CryptoError) -> IdentityError {
    tracing::error!("could not seal or open an MFA secret; check DHABOK_MASTER_KEY");
    IdentityError::Hashing
}

impl Mfa {
    #[must_use]
    pub const fn new(pool: PgPool, secrets: SecretBox) -> Self {
        Self { pool, secrets }
    }

    /// Whether the user has confirmed an authenticator, and recovery codes left.
    ///
    /// # Errors
    /// Returns a database error.
    pub async fn status(&self, user_id: Uuid) -> Result<MfaStatus, IdentityError> {
        let row = sqlx::query(
            "SELECT EXISTS (SELECT 1 FROM user_mfa_totp WHERE user_id = $1 AND confirmed_at IS NOT NULL) AS enrolled,
                    (SELECT count(*) FROM mfa_recovery_codes WHERE user_id = $1 AND used_at IS NULL) AS left_codes",
        )
        .bind(user_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(MfaStatus {
            enrolled: row.try_get("enrolled")?,
            recovery_codes_left: row.try_get("left_codes")?,
        })
    }

    /// Starts (or restarts) enrollment with a fresh secret.
    ///
    /// # Errors
    /// `MfaAlreadyEnrolled` once an authenticator is confirmed.
    pub async fn start_enrollment(
        &self,
        user_id: Uuid,
        account_label: &str,
        issuer: &str,
        client: &ClientInfo,
    ) -> Result<Enrollment, IdentityError> {
        let mut secret = [0_u8; SECRET_BYTES];
        rand::fill(&mut secret);
        let sealed = self
            .secrets
            .seal(&secret, &context(user_id))
            .map_err(sealing_failed)?;
        let updated = sqlx::query(
            "INSERT INTO user_mfa_totp (user_id, secret_sealed) VALUES ($1, $2)
             ON CONFLICT (user_id) DO UPDATE
                SET secret_sealed = EXCLUDED.secret_sealed, last_used_step = 0, created_at = now()
              WHERE user_mfa_totp.confirmed_at IS NULL",
        )
        .bind(user_id)
        .bind(&sealed)
        .execute(&self.pool)
        .await?
        .rows_affected();
        if updated == 0 {
            return Err(IdentityError::MfaAlreadyEnrolled);
        }
        security::record(
            &self.pool,
            Some(user_id),
            actions::ENROLL_STARTED,
            true,
            client,
        )
        .await;
        let b32 = base32_encode(&secret);
        Ok(Enrollment {
            otpauth_uri: otpauth_uri(issuer, account_label, &b32),
            secret: b32,
        })
    }

    /// Confirms enrollment with a first code from the app. Marks the current
    /// session verified and returns the recovery codes (shown once).
    ///
    /// # Errors
    /// `MfaNotEnrolled` without a started enrollment, `MfaAlreadyEnrolled`
    /// once confirmed, `InvalidMfaCode` for a wrong code.
    pub async fn confirm_enrollment(
        &self,
        user_id: Uuid,
        session_id: Uuid,
        code: &str,
        client: &ClientInfo,
    ) -> Result<Vec<String>, IdentityError> {
        let row = sqlx::query(
            "SELECT secret_sealed, confirmed_at IS NOT NULL AS confirmed, last_used_step
               FROM user_mfa_totp WHERE user_id = $1",
        )
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(IdentityError::MfaNotEnrolled)?;
        if row.try_get::<bool, _>("confirmed")? {
            return Err(IdentityError::MfaAlreadyEnrolled);
        }
        let secret = self
            .secrets
            .open(
                &row.try_get::<Vec<u8>, _>("secret_sealed")?,
                &context(user_id),
            )
            .map_err(sealing_failed)?;
        let last: i64 = row.try_get("last_used_step")?;
        let Some(step) = matching_step(&secret, code, now_step(), u64::try_from(last).unwrap_or(0))
        else {
            security::record(&self.pool, Some(user_id), actions::FAILED, false, client).await;
            return Err(IdentityError::InvalidMfaCode);
        };

        let codes: Vec<String> = (0..RECOVERY_CODES).map(|_| new_recovery_code()).collect();
        let mut tx = self.pool.begin().await?;
        let confirmed = sqlx::query(
            "UPDATE user_mfa_totp SET confirmed_at = now(), last_used_step = $2
              WHERE user_id = $1 AND confirmed_at IS NULL AND last_used_step < $2",
        )
        .bind(user_id)
        .bind(i64::try_from(step).unwrap_or(i64::MAX))
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if confirmed == 0 {
            return Err(IdentityError::InvalidMfaCode);
        }
        sqlx::query("DELETE FROM mfa_recovery_codes WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        for code in &codes {
            sqlx::query(
                "INSERT INTO mfa_recovery_codes (id, user_id, code_hash) VALUES ($1, $2, $3)",
            )
            .bind(Uuid::now_v7())
            .bind(user_id)
            .bind(recovery_hash(code).unwrap_or_default())
            .execute(&mut *tx)
            .await?;
        }
        mark_session(&mut tx, session_id, user_id).await?;
        tx.commit().await?;
        security::record(&self.pool, Some(user_id), actions::ENROLLED, true, client).await;
        Ok(codes)
    }

    /// Checks a code from the app, or a recovery code, and marks the session
    /// verified.
    ///
    /// # Errors
    /// `MfaNotEnrolled` without a confirmed authenticator, `InvalidMfaCode`
    /// for a wrong, reused or expired code.
    pub async fn verify(
        &self,
        user_id: Uuid,
        session_id: Uuid,
        code: &str,
        client: &ClientInfo,
    ) -> Result<(), IdentityError> {
        let row = sqlx::query(
            "SELECT secret_sealed, last_used_step FROM user_mfa_totp
              WHERE user_id = $1 AND confirmed_at IS NOT NULL",
        )
        .bind(user_id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(IdentityError::MfaNotEnrolled)?;

        let mut tx = self.pool.begin().await?;
        let action = if normalize_totp(code).is_some() {
            let secret = self
                .secrets
                .open(
                    &row.try_get::<Vec<u8>, _>("secret_sealed")?,
                    &context(user_id),
                )
                .map_err(sealing_failed)?;
            let last: i64 = row.try_get("last_used_step")?;
            let accepted =
                match matching_step(&secret, code, now_step(), u64::try_from(last).unwrap_or(0)) {
                    Some(step) => {
                        sqlx::query(
                            "UPDATE user_mfa_totp SET last_used_step = $2
                          WHERE user_id = $1 AND last_used_step < $2",
                        )
                        .bind(user_id)
                        .bind(i64::try_from(step).unwrap_or(i64::MAX))
                        .execute(&mut *tx)
                        .await?
                        .rows_affected()
                            == 1
                    }
                    None => false,
                };
            accepted.then_some(actions::VERIFIED)
        } else if let Some(hash) = recovery_hash(code) {
            let used = sqlx::query(
                "UPDATE mfa_recovery_codes SET used_at = now()
                  WHERE user_id = $1 AND code_hash = $2 AND used_at IS NULL",
            )
            .bind(user_id)
            .bind(hash)
            .execute(&mut *tx)
            .await?
            .rows_affected();
            (used == 1).then_some(actions::RECOVERY_CODE_USED)
        } else {
            None
        };
        let Some(action) = action else {
            drop(tx);
            security::record(&self.pool, Some(user_id), actions::FAILED, false, client).await;
            return Err(IdentityError::InvalidMfaCode);
        };
        mark_session(&mut tx, session_id, user_id).await?;
        tx.commit().await?;
        security::record(&self.pool, Some(user_id), action, true, client).await;
        Ok(())
    }

    /// Turns two-step verification off, after a fresh code from the app (or
    /// a recovery code): removes the authenticator and the recovery codes.
    /// Platform staff will be asked to set it up again for the Admin Portal.
    ///
    /// # Errors
    /// As [`Self::verify`].
    pub async fn disable(
        &self,
        user_id: Uuid,
        session_id: Uuid,
        code: &str,
        client: &ClientInfo,
    ) -> Result<(), IdentityError> {
        self.verify(user_id, session_id, code, client).await?;
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM mfa_recovery_codes WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM user_mfa_totp WHERE user_id = $1")
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        security::record(&self.pool, Some(user_id), actions::DISABLED, true, client).await;
        Ok(())
    }
}

async fn mark_session(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    session_id: Uuid,
    user_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE sessions SET mfa_verified_at = now()
          WHERE id = $1 AND user_id = $2 AND revoked_at IS NULL",
    )
    .bind(session_id)
    .bind(user_id)
    .execute(&mut **tx)
    .await
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    // RFC 6238 appendix B, SHA-1 secret "12345678901234567890".
    const RFC_SECRET: &[u8] = b"12345678901234567890";

    #[test]
    fn matches_the_rfc_6238_test_vectors() {
        // The RFC lists 8-digit values; the last 6 digits are the 6-digit code.
        for (time, eight) in [
            (59_u64, 94_287_082_u32),
            (1_111_111_109, 7_081_804),
            (1_111_111_111, 14_050_471),
            (1_234_567_890, 89_005_924),
            (2_000_000_000, 69_279_037),
            (20_000_000_000, 65_353_130),
        ] {
            assert_eq!(
                code_at(RFC_SECRET, step_at(time)),
                eight % 1_000_000,
                "time {time}"
            );
        }
    }

    #[test]
    fn accepts_adjacent_steps_once_and_rejects_others() {
        let now = 1_000_000;
        let code = |s| format!("{:06}", code_at(RFC_SECRET, s));
        assert_eq!(matching_step(RFC_SECRET, &code(now), now, 0), Some(now));
        assert_eq!(
            matching_step(RFC_SECRET, &code(now - 1), now, 0),
            Some(now - 1)
        );
        assert_eq!(
            matching_step(RFC_SECRET, &code(now + 1), now, 0),
            Some(now + 1)
        );
        assert_eq!(matching_step(RFC_SECRET, &code(now - 2), now, 0), None);
        // Already used: the same or an older step is refused.
        assert_eq!(matching_step(RFC_SECRET, &code(now), now, now), None);
        // Spaces are fine; letters and wrong lengths are not.
        let spaced = format!("{} {}", &code(now)[..3], &code(now)[3..]);
        assert_eq!(matching_step(RFC_SECRET, &spaced, now, 0), Some(now));
        assert_eq!(matching_step(RFC_SECRET, "12345", now, 0), None);
        assert_eq!(matching_step(RFC_SECRET, "abcdef", now, 0), None);
    }

    #[test]
    fn base32_matches_rfc_4648() {
        assert_eq!(base32_encode(b""), "");
        assert_eq!(base32_encode(b"f"), "MY");
        assert_eq!(base32_encode(b"foobar"), "MZXW6YTBOI");
        assert_eq!(
            base32_encode(RFC_SECRET),
            "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ"
        );
        assert_eq!(base32_decode("mzxw6ytboi"), Some(b"foobar".to_vec()));
        assert_eq!(base32_decode("MZ1"), None);
    }

    #[test]
    fn recovery_codes_are_distinct_and_normalize() {
        let a = new_recovery_code();
        let b = new_recovery_code();
        assert_ne!(a, b);
        assert_eq!(a.len(), 14);
        assert_eq!(
            recovery_hash(&a),
            recovery_hash(&a.to_uppercase().replace('-', " "))
        );
        assert_eq!(recovery_hash("short"), None);
    }

    #[test]
    fn otpauth_uri_escapes_labels() {
        let uri = otpauth_uri("Dhabok AI", "a+b@example.com", "ABC");
        assert_eq!(
            uri,
            "otpauth://totp/Dhabok%20AI:a%2Bb@example.com?secret=ABC&issuer=Dhabok%20AI&algorithm=SHA1&digits=6&period=30"
        );
    }
}
