//! Encryption of secrets stored in the database (MFA secrets now; SMTP
//! passwords, provider API keys and similar later).
//!
//! One master key (`DHABOK_MASTER_KEY`, 32 random bytes) lives outside the
//! database. Each value is sealed with AES-256-GCM under a fresh random
//! 96-bit nonce. The caller passes "associated data" naming what the value
//! is (for example `mfa_totp:<user id>`), so a sealed value copied into
//! another row or column fails to open.
//!
//! Stored format: `version (1 byte) || nonce (12 bytes) || ciphertext+tag`.

use aes_gcm::aead::{Aead as _, Generate as _, KeyInit as _, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use base64::Engine as _;

const VERSION: u8 = 1;
const NONCE_LEN: usize = 12;

/// Why a sealed value could not be opened or a key could not be read.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CryptoError {
    #[error("the master key must be 32 bytes, as 64 hex characters or base64")]
    BadKey,
    #[error("the sealed value is malformed, was sealed for something else, or the key is wrong")]
    Open,
    #[error("encryption failed")]
    Seal,
}

/// Seals and opens secrets with the master key.
#[derive(Clone)]
pub struct SecretBox {
    cipher: Aes256Gcm,
}

impl std::fmt::Debug for SecretBox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretBox([redacted])")
    }
}

impl SecretBox {
    /// Builds the box from the configured key text: 64 hex characters or
    /// standard base64 of 32 bytes.
    ///
    /// # Errors
    /// `BadKey` when the text is not 32 bytes in either form.
    pub fn from_key_text(text: &str) -> Result<Self, CryptoError> {
        let text = text.trim();
        let bytes = decode_hex(text)
            .or_else(|| base64::engine::general_purpose::STANDARD.decode(text).ok())
            .filter(|b| b.len() == 32)
            .ok_or(CryptoError::BadKey)?;
        let key = Key::<Aes256Gcm>::try_from(bytes.as_slice()).map_err(|_| CryptoError::BadKey)?;
        Ok(Self {
            cipher: Aes256Gcm::new(&key),
        })
    }

    /// Encrypts `plaintext`, binding it to `context`.
    ///
    /// # Errors
    /// `Seal` if the cipher fails (it does not for valid input).
    pub fn seal(&self, plaintext: &[u8], context: &str) -> Result<Vec<u8>, CryptoError> {
        let nonce = Nonce::<aes_gcm::aead::consts::U12>::generate();
        let sealed = self
            .cipher
            .encrypt(
                &nonce,
                Payload {
                    msg: plaintext,
                    aad: context.as_bytes(),
                },
            )
            .map_err(|_| CryptoError::Seal)?;
        let mut out = Vec::with_capacity(1 + NONCE_LEN + sealed.len());
        out.push(VERSION);
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&sealed);
        Ok(out)
    }

    /// Decrypts a value from [`SecretBox::seal`] sealed with the same `context`.
    ///
    /// # Errors
    /// `Open` when the value is malformed, tampered with, sealed for another
    /// context, or sealed with another key.
    pub fn open(&self, sealed: &[u8], context: &str) -> Result<Vec<u8>, CryptoError> {
        let (&version, rest) = sealed.split_first().ok_or(CryptoError::Open)?;
        if version != VERSION || rest.len() < NONCE_LEN + 16 {
            return Err(CryptoError::Open);
        }
        let (nonce, ciphertext) = rest.split_at(NONCE_LEN);
        let nonce =
            Nonce::<aes_gcm::aead::consts::U12>::try_from(nonce).map_err(|_| CryptoError::Open)?;
        self.cipher
            .decrypt(
                &nonce,
                Payload {
                    msg: ciphertext,
                    aad: context.as_bytes(),
                },
            )
            .map_err(|_| CryptoError::Open)
    }
}

fn decode_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

    fn sb() -> SecretBox {
        SecretBox::from_key_text(KEY).unwrap_or_else(|e| panic!("{e}"))
    }

    #[test]
    fn round_trips_and_uses_a_fresh_nonce() {
        let b = sb();
        let one = b.seal(b"secret", "ctx").unwrap_or_default();
        let two = b.seal(b"secret", "ctx").unwrap_or_default();
        assert_ne!(one, two, "same plaintext must not give the same ciphertext");
        assert_eq!(b.open(&one, "ctx"), Ok(b"secret".to_vec()));
    }

    #[test]
    fn rejects_another_context_tampering_and_another_key() {
        let b = sb();
        let mut sealed = b.seal(b"secret", "mfa_totp:a").unwrap_or_default();
        assert_eq!(b.open(&sealed, "mfa_totp:b"), Err(CryptoError::Open));
        let other = SecretBox::from_key_text(&"ab".repeat(32)).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(other.open(&sealed, "mfa_totp:a"), Err(CryptoError::Open));
        if let Some(last) = sealed.last_mut() {
            *last ^= 1;
        }
        assert_eq!(b.open(&sealed, "mfa_totp:a"), Err(CryptoError::Open));
        assert_eq!(b.open(&[], "x"), Err(CryptoError::Open));
    }

    #[test]
    fn accepts_hex_or_base64_keys_of_32_bytes_only() {
        assert!(
            SecretBox::from_key_text(&base64::engine::general_purpose::STANDARD.encode([7_u8; 32]))
                .is_ok()
        );
        assert!(SecretBox::from_key_text("abcd").is_err());
        assert!(SecretBox::from_key_text(&"0".repeat(62)).is_err());
        assert!(SecretBox::from_key_text("").is_err());
    }

    #[test]
    fn debug_output_hides_the_key() {
        assert_eq!(format!("{:?}", sb()), "SecretBox([redacted])");
    }
}
