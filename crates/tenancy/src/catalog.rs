//! The role catalogue as customers see it: roles that can be given to
//! members of an organization. The list comes from the database, so roles
//! added there (for example by modules) appear without a code change.

use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row as _};
use utoipa::ToSchema;

/// A role that can be given in an invitation.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct AssignableRole {
    pub key: String,
    /// `tenant` (a role) or `bundle` (extra permissions on top of a role).
    pub kind: String,
    /// `tenant` (organization-wide only) or `workspace` (organization-wide or one workspace).
    pub scope_level: String,
    /// Permission keys, sorted.
    pub permissions: Vec<String>,
}

/// Tenant roles and bundles, organization-wide roles first.
///
/// # Errors
/// Returns a database error.
pub async fn assignable_roles(pool: &PgPool) -> Result<Vec<AssignableRole>, sqlx::Error> {
    let rows = sqlx::query(
        "SELECT r.key, r.kind, r.scope_level,
                coalesce(array_agg(rp.permission_key ORDER BY rp.permission_key)
                         FILTER (WHERE rp.permission_key IS NOT NULL), '{}') AS permissions
           FROM roles r LEFT JOIN role_permissions rp ON rp.role_key = r.key
          WHERE r.kind IN ('tenant', 'bundle')
          GROUP BY r.key, r.kind, r.scope_level
          ORDER BY array_position(ARRAY['tenant', 'workspace'], r.scope_level),
                   array_position(ARRAY['tenant', 'bundle'], r.kind), r.key",
    )
    .fetch_all(pool)
    .await?;
    rows.iter()
        .map(|r| {
            Ok(AssignableRole {
                key: r.try_get("key")?,
                kind: r.try_get("kind")?,
                scope_level: r.try_get("scope_level")?,
                permissions: r.try_get("permissions")?,
            })
        })
        .collect()
}
