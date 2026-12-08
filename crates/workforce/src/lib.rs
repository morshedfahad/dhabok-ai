//! The AI workforce (docs/workforce).
//!
//! Capability keys and matching agents to the capabilities a piece of work
//! needs (Phase 3); the Master AI CEO's plan format, its checks and what the
//! planner model is told (Phase 4). No business type, department or role is
//! known here: they are data. Later phases add the task runtime.

pub mod matching;
pub mod plan;
pub mod planner;

/// Most capabilities on one agent version (matches the database check).
pub const MAX_AGENT_CAPABILITIES: usize = 20;

/// A capability key: one or two lower-case parts joined by `.`, each a letter
/// then letters, digits or `_`, at most 31 characters each
/// (e.g. `content.write`). Matches the database check.
#[must_use]
pub fn valid_key(key: &str) -> bool {
    let mut parts = key.split('.');
    let part_ok = |p: &str| {
        let mut chars = p.chars();
        p.len() <= 31
            && chars.next().is_some_and(|c| c.is_ascii_lowercase())
            && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    };
    match (parts.next(), parts.next(), parts.next()) {
        (Some(a), None, None) => part_ok(a),
        (Some(a), Some(b), None) => part_ok(a) && part_ok(b),
        _ => false,
    }
}

/// Trims, drops duplicates and sorts capability keys; `None` when one is
/// malformed or there are more than `max`.
#[must_use]
pub fn normalize_keys(keys: &[String], max: usize) -> Option<Vec<String>> {
    let mut out: Vec<String> = keys.iter().map(|k| k.trim().to_owned()).collect();
    if !out.iter().all(|k| valid_key(k)) {
        return None;
    }
    out.sort_unstable();
    out.dedup();
    (out.len() <= max).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_follow_the_database_rule() {
        for ok in ["content", "content.write", "a1_b.c_2", &"a".repeat(31)] {
            assert!(valid_key(ok), "{ok}");
        }
        for bad in [
            "",
            "Content",
            "1content",
            "content.",
            ".write",
            "a.b.c",
            "content-write",
            "content write",
            &"a".repeat(32),
        ] {
            assert!(!valid_key(bad), "{bad}");
        }
    }

    #[test]
    fn keys_are_normalized() {
        let keys = vec![" b.x ".to_owned(), "a".to_owned(), "b.x".to_owned()];
        assert_eq!(
            normalize_keys(&keys, 5),
            Some(vec!["a".to_owned(), "b.x".to_owned()])
        );
        assert_eq!(normalize_keys(&keys, 1), None);
        assert_eq!(normalize_keys(&["Bad".to_owned()], 5), None);
    }
}
