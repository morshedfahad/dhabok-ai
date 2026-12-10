//! Admin module: platform staff access and the operations behind
//! `/api/v1/admin/*` (Phase 2, slice 3).
//!
//! It runs on its own database role, `dhabok_admin` (see
//! `infrastructure::db::connect_admin_lazy`), separate from the customer
//! app's `dhabok_app`. Every function here expects a connection on that role,
//! except [`bootstrap`], which the command line runs as the database owner.
//!
//! Rules this crate enforces:
//! - every operation checks a platform permission (`admin.*`) first;
//! - every change is written to the append-only platform audit log in the
//!   same transaction, so a change without a record can't happen;
//! - staff can't disable themselves, and only holders of
//!   `admin.roles.manage` can disable another staff member.

pub mod access;
pub mod agent_templates;
pub mod ai;
pub mod audit;
pub mod bootstrap;
pub mod branding;
pub mod capabilities;
pub mod credits;
pub mod department_templates;
pub mod error;
pub mod google;
pub mod growth;
pub mod help;
pub mod knowledge;
pub mod languages;
pub mod markets;
pub mod modules;
pub mod monitoring;
pub mod payments;
pub mod roles;
pub mod settings;
pub mod social;
pub mod templates;
pub mod tenants;
pub mod tools;
pub mod users;
pub mod workflow_templates;
pub mod workflows;
pub mod workforce;

pub use access::{AdminPermission, PlatformAccess};
pub use error::AdminError;

use std::net::IpAddr;

/// Request details stored with audit records.
#[derive(Clone, Debug, Default)]
pub struct RequestMeta {
    pub request_id: Option<String>,
    pub ip: Option<IpAddr>,
}

/// One page of a list.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
pub struct Page<T> {
    pub items: Vec<T>,
    /// Total matches, for paging.
    pub total: i64,
}

/// Clamps paging input to safe values.
#[must_use]
pub fn paging(limit: Option<i64>, offset: Option<i64>) -> (i64, i64) {
    (
        limit.unwrap_or(50).clamp(1, 200),
        offset.unwrap_or(0).max(0),
    )
}

/// Escapes `%`, `_` and `\` for a `LIKE` pattern, and wraps it for "contains".
#[must_use]
pub fn contains_pattern(query: &str) -> String {
    let mut out = String::from("%");
    for c in query.trim().chars().take(100) {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paging_is_clamped() {
        assert_eq!(paging(None, None), (50, 0));
        assert_eq!(paging(Some(10_000), Some(-5)), (200, 0));
        assert_eq!(paging(Some(0), Some(30)), (1, 30));
    }

    #[test]
    fn like_patterns_are_escaped() {
        assert_eq!(contains_pattern(" a%b_c\\ "), "%a\\%b\\_c\\\\%");
    }
}
