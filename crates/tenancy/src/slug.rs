//! URL-safe identifiers for tenants and workspaces.

use uuid::Uuid;

/// Builds a slug from a display name: lowercase ASCII letters and digits
/// separated by single hyphens, at most 48 characters. Names with no ASCII
/// letters or digits (for example, Bangla-only names) get a random slug.
#[must_use]
pub fn from_name(name: &str) -> String {
    let mut slug = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c.to_ascii_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
        if slug.len() >= 40 {
            break;
        }
    }
    let slug = slug.trim_matches('-').to_owned();
    if slug.len() >= 2 { slug } else { random() }
}

/// A random fallback slug, for example `t-3f9a1c2b`.
#[must_use]
pub fn random() -> String {
    let id = Uuid::now_v7().simple().to_string();
    format!("t-{}", &id[id.len() - 8..])
}

/// Adds a short random suffix to resolve a clash.
#[must_use]
pub fn with_suffix(slug: &str) -> String {
    let id = Uuid::now_v7().simple().to_string();
    let base: String = slug.chars().take(39).collect();
    format!("{}-{}", base.trim_end_matches('-'), &id[id.len() - 6..])
}

/// True for slugs the database accepts.
#[must_use]
pub fn is_valid(slug: &str) -> bool {
    let len = slug.len();
    (1..=48).contains(&len)
        && slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !slug.starts_with('-')
        && !slug.ends_with('-')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_from_names() {
        assert_eq!(from_name("Acme Trading Ltd."), "acme-trading-ltd");
        assert_eq!(from_name("  Dhaka -- Office  "), "dhaka-office");
        assert!(from_name("ঢাকা অফিস").starts_with("t-"));
        assert!(is_valid(&from_name(&"Long Name ".repeat(20))));
    }

    #[test]
    fn suffixed_slugs_stay_valid() {
        let s = with_suffix(&"a".repeat(48));
        assert!(is_valid(&s), "{s}");
        assert!(!is_valid("-bad"));
        assert!(!is_valid("Bad"));
    }
}
