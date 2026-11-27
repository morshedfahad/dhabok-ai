//! Random tokens for sessions, CSRF and email links.
//!
//! A token is 32 random bytes from the operating-system-seeded CSPRNG,
//! encoded as URL-safe base64. Only its SHA-256 hash is ever stored, so a
//! database leak doesn't reveal usable tokens.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest as _, Sha256};
use subtle::ConstantTimeEq as _;

/// Length of a token's random part, in bytes.
pub const TOKEN_BYTES: usize = 32;

/// A newly created token: the plain value goes to the user once, the hash is stored.
#[derive(Clone)]
pub struct NewToken {
    pub plain: String,
    pub hash: Vec<u8>,
}

impl std::fmt::Debug for NewToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NewToken([redacted])")
    }
}

/// Creates a new random token.
#[must_use]
pub fn generate() -> NewToken {
    let mut bytes = [0_u8; TOKEN_BYTES];
    rand::fill(&mut bytes);
    let plain = URL_SAFE_NO_PAD.encode(bytes);
    let hash = hash(&plain);
    NewToken { plain, hash }
}

/// SHA-256 of a token's text form.
#[must_use]
pub fn hash(plain: &str) -> Vec<u8> {
    Sha256::digest(plain.as_bytes()).to_vec()
}

/// Rejects obviously malformed input before touching the database.
#[must_use]
pub fn looks_valid(plain: &str) -> bool {
    plain.len() == 43
        && plain
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Compares a presented token with a stored hash in constant time.
#[must_use]
pub fn matches(plain: &str, stored_hash: &[u8]) -> bool {
    hash(plain).ct_eq(stored_hash).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_unique_and_well_formed() {
        let a = generate();
        let b = generate();
        assert_ne!(a.plain, b.plain);
        assert!(looks_valid(&a.plain), "{}", a.plain.len());
        assert_eq!(a.hash.len(), 32);
        assert!(matches(&a.plain, &a.hash));
        assert!(!matches(&b.plain, &a.hash));
    }

    #[test]
    fn malformed_tokens_are_rejected() {
        assert!(!looks_valid(""));
        assert!(!looks_valid("short"));
        assert!(!looks_valid(&"a".repeat(42)));
        assert!(!looks_valid(&format!("{}!", "a".repeat(42))));
    }

    #[test]
    fn debug_hides_the_token() {
        let t = generate();
        assert!(!format!("{t:?}").contains(&t.plain));
    }
}
