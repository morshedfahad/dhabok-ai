//! The role catalogue with each role's permissions.

use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, Row as _};
use utoipa::ToSchema;

use crate::access::{AdminPermission, PlatformAccess};
use crate::error::AdminError;

/// One role.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct RoleView {
    pub key: String,
    /// `platform`, `tenant` or `bundle`.
    pub kind: String,
    /// Where a binding applies: `platform`, `tenant` or `workspace`.
    pub scope_level: String,
    /// Permission keys, sorted.
    pub permissions: Vec<String>,
}

/// Every role, platform roles first.
///
/// # Errors
/// `Forbidden` without `admin.roles.read`; database errors.
pub async fn list(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<Vec<RoleView>, AdminError> {
    access.require(AdminPermission::RolesRead)?;
    let rows = sqlx::query(
        "SELECT r.key, r.kind, r.scope_level,
                coalesce(array_agg(rp.permission_key ORDER BY rp.permission_key)
                         FILTER (WHERE rp.permission_key IS NOT NULL), '{}') AS permissions
           FROM roles r LEFT JOIN role_permissions rp ON rp.role_key = r.key
          GROUP BY r.key, r.kind, r.scope_level
          ORDER BY array_position(ARRAY['platform', 'tenant', 'bundle'], r.kind), r.key",
    )
    .fetch_all(conn)
    .await?;
    rows.iter()
        .map(|r| {
            Ok(RoleView {
                key: r.try_get("key")?,
                kind: r.try_get("kind")?,
                scope_level: r.try_get("scope_level")?,
                permissions: r.try_get("permissions")?,
            })
        })
        .collect::<Result<_, sqlx::Error>>()
        .map_err(AdminError::from)
}
