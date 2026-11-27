//! Identifier types.

use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Correlates one HTTP request across logs, traces and error responses.
///
/// Generated as a UUIDv7 (time-ordered) unless a trusted upstream supplied one.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RequestId(String);

impl RequestId {
    /// Longest accepted request ID from a trusted upstream.
    pub const MAX_LEN: usize = 128;

    /// Creates a new random, time-ordered request ID.
    #[must_use]
    pub fn generate() -> Self {
        Self(Uuid::now_v7().to_string())
    }

    /// Accepts an upstream-supplied ID only if it is short and made of safe
    /// characters, so it can't be used for log injection.
    #[must_use]
    pub fn parse_trusted(value: &str) -> Option<Self> {
        let valid = !value.is_empty()
            && value.len() <= Self::MAX_LEN
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
        valid.then(|| Self(value.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_ids_are_uuid_v7() {
        let id = RequestId::generate();
        let parsed = Uuid::parse_str(id.as_str()).ok();
        assert_eq!(parsed.map(|u| u.get_version_num()), Some(7));
    }

    #[test]
    fn trusted_ids_reject_unsafe_input() {
        assert!(RequestId::parse_trusted("abc-123_x.y").is_some());
        assert!(RequestId::parse_trusted("").is_none());
        assert!(RequestId::parse_trusted("bad id").is_none());
        assert!(RequestId::parse_trusted("line\nbreak").is_none());
        assert!(RequestId::parse_trusted(&"a".repeat(RequestId::MAX_LEN + 1)).is_none());
    }
}
