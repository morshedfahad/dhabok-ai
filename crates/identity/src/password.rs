//! Password policy, hashing and the leaked-password check (ADR-002).
//!
//! - Argon2id with the OWASP-recommended parameters (19 MiB, 2 iterations, 1 lane).
//! - 12 to 128 characters; long passphrases are encouraged, no composition rules.
//! - Rejected if it appears in the bundled leaked-password list, or (when
//!   enabled) in Have I Been Pwned via its k-anonymity range API.

use std::collections::HashSet;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher as _, PasswordVerifier as _};
use async_trait::async_trait;
use sha1::{Digest as _, Sha1};

use crate::error::{FieldError, IdentityError};

pub const MIN_LENGTH: usize = 12;
pub const MAX_LENGTH: usize = 128;

static COMMON: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    include_str!("../data/common-passwords.txt")
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .collect()
});

/// A hash of a fixed password, verified when no account exists so failed
/// sign-ins take the same time whether or not the email is registered.
static DUMMY_HASH: LazyLock<String> = LazyLock::new(|| {
    Argon2::default()
        .hash_password(b"dhabok-timing-equalizer")
        .map(|h| h.to_string())
        .unwrap_or_default()
});

/// Checks whether a password is known to be leaked.
#[async_trait]
pub trait BreachChecker: Send + Sync {
    /// `true` when the password is known to be compromised.
    async fn is_breached(&self, password: &str) -> bool;
}

/// The bundled list only. No network access.
pub struct OfflineList;

#[async_trait]
impl BreachChecker for OfflineList {
    async fn is_breached(&self, password: &str) -> bool {
        COMMON.contains(password.to_lowercase().as_str())
    }
}

/// The bundled list plus Have I Been Pwned. Only the first 5 hex characters of
/// the password's SHA-1 leave the server (k-anonymity), and responses are
/// padded so their size reveals nothing. If the service can't be reached, the
/// offline list still applies (fail open on the network check only).
pub struct HibpRange {
    client: reqwest::Client,
    base_url: String,
}

impl HibpRange {
    /// # Errors
    /// Returns an error if the HTTP client can't be built.
    pub fn new(base_url: impl Into<String>) -> Result<Self, reqwest::Error> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(3))
            .user_agent("dhabok-ai-password-check")
            .build()?;
        Ok(Self {
            client,
            base_url: base_url.into(),
        })
    }
}

#[async_trait]
impl BreachChecker for HibpRange {
    async fn is_breached(&self, password: &str) -> bool {
        if OfflineList.is_breached(password).await {
            return true;
        }
        let digest = sha1_hex(password);
        let (prefix, suffix) = digest.split_at(5);
        let url = format!("{}/range/{prefix}", self.base_url.trim_end_matches('/'));
        let response = self
            .client
            .get(&url)
            .header("Add-Padding", "true")
            .send()
            .await;
        let body = match response {
            Ok(r) if r.status().is_success() => r.text().await.unwrap_or_default(),
            _ => {
                tracing::warn!("breached-password service unavailable; offline list used");
                return false;
            }
        };
        body.lines().any(|line| {
            line.split_once(':')
                .is_some_and(|(s, count)| s.eq_ignore_ascii_case(suffix) && count.trim() != "0")
        })
    }
}

fn sha1_hex(password: &str) -> String {
    // HIBP's range API is defined over SHA-1; it is used here only as a lookup
    // key, never to store passwords.
    Sha1::digest(password.as_bytes())
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect()
}

/// Shared handle to the configured checker.
pub type SharedBreachChecker = Arc<dyn BreachChecker>;

/// Validates a new password. `email` and `display_name` are rejected as passwords.
///
/// # Errors
/// Returns a validation error naming the broken rule.
pub async fn validate_new(
    password: &str,
    email: &str,
    display_name: &str,
    checker: &dyn BreachChecker,
) -> Result<(), IdentityError> {
    let chars = password.chars().count();
    let code = if chars < MIN_LENGTH {
        Some("too_short")
    } else if chars > MAX_LENGTH {
        Some("too_long")
    } else if password.trim().is_empty() {
        Some("too_short")
    } else if is_personal(password, email, display_name) {
        Some("too_personal")
    } else if checker.is_breached(password).await {
        Some("breached")
    } else {
        None
    };
    match code {
        Some(code) => Err(IdentityError::Validation(vec![FieldError {
            field: "password",
            code,
        }])),
        None => Ok(()),
    }
}

fn is_personal(password: &str, email: &str, display_name: &str) -> bool {
    let p = password.to_lowercase();
    let local = email.split('@').next().unwrap_or_default().to_lowercase();
    p == email.to_lowercase()
        || (local.len() >= 4 && p.contains(&local))
        || (display_name.chars().count() >= 4 && p == display_name.to_lowercase())
}

/// Hashes a password with Argon2id. CPU-heavy: runs on a blocking thread.
///
/// # Errors
/// Returns an error if hashing fails.
pub async fn hash(password: String) -> Result<String, IdentityError> {
    tokio::task::spawn_blocking(move || {
        Argon2::default()
            .hash_password(password.as_bytes())
            .map(|h| h.to_string())
            .map_err(|_| IdentityError::Hashing)
    })
    .await
    .map_err(|_| IdentityError::Hashing)?
}

/// Verifies a password against a stored hash, or against a dummy hash when
/// `stored` is `None`, so both cases cost the same time.
pub async fn verify(password: String, stored: Option<String>) -> bool {
    let has_account = stored.is_some();
    let stored = stored.unwrap_or_else(|| DUMMY_HASH.clone());
    let ok = tokio::task::spawn_blocking(move || {
        PasswordHash::new(&stored).is_ok_and(|parsed| {
            Argon2::default()
                .verify_password(password.as_bytes(), &parsed)
                .is_ok()
        })
    })
    .await
    .unwrap_or(false);
    ok && has_account
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(pw: &str) -> Option<&'static str> {
        let rt = tokio::runtime::Builder::new_current_thread().build().ok()?;
        rt.block_on(validate_new(
            pw,
            "rahim.uddin@example.com",
            "Rahim Uddin",
            &OfflineList,
        ))
        .err()
        .and_then(|e| match e {
            IdentityError::Validation(v) => v.first().map(|f| f.code),
            _ => None,
        })
    }

    #[test]
    fn length_rules() {
        assert_eq!(check("short-pass1"), Some("too_short"));
        assert_eq!(check(&"x".repeat(129)), Some("too_long"));
        assert_eq!(check("a calm river runs at dawn"), None);
    }

    #[test]
    fn personal_and_leaked_passwords_are_rejected() {
        assert_eq!(check("rahim.uddin-2026!"), Some("too_personal"));
        assert_eq!(check("rahim.uddin@example.com"), Some("too_personal"));
        // From the bundled leaked list (case-insensitive).
        assert_eq!(check("123456789012"), Some("breached"));
        assert_eq!(check("QWERTYUIOPASDFGH"), Some("breached"));
    }

    #[test]
    fn bundled_list_is_loaded() {
        assert!(COMMON.len() > 40_000, "{}", COMMON.len());
        assert!(COMMON.iter().all(|p| p.chars().count() >= MIN_LENGTH));
    }

    #[test]
    fn sha1_matches_a_known_vector() {
        // SHA-1("password") is a published test vector.
        assert_eq!(
            sha1_hex("password"),
            "5BAA61E4C9B93F3F0682250B6CF8331B7EE68FD8"
        );
    }

    #[tokio::test]
    async fn hash_and_verify_round_trip() {
        let h = hash("a calm river runs at dawn".into())
            .await
            .unwrap_or_default();
        assert!(h.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"), "{h}");
        assert!(verify("a calm river runs at dawn".into(), Some(h.clone())).await);
        assert!(!verify("a calm river runs at dusk".into(), Some(h)).await);
        // No account: never succeeds, even with the dummy password.
        assert!(!verify("dhabok-timing-equalizer".into(), None).await);
    }
}
