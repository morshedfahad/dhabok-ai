//! Members of a tenant and their role bindings.

use serde::Serialize;
use sqlx::{PgPool, Row as _};
use uuid::Uuid;

use crate::access::Permission;
use crate::context;
use crate::error::TenancyError;
use crate::tenants::require_member;

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct Binding {
    pub role: String,
    /// `None` means tenant-wide.
    pub workspace_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct MemberView {
    pub membership_id: Uuid,
    pub user_id: Uuid,
    pub email: String,
    pub display_name: String,
    pub status: String,
    pub roles: Vec<Binding>,
}

/// Lists members. Without a workspace: everyone (needs `member.read`
/// tenant-wide). With a workspace: members who can reach it (needs
/// `member.read` there).
///
/// # Errors
/// `NotFound` for non-members or unreadable workspaces, `Forbidden` without
/// tenant-wide `member.read`.
pub async fn list(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Option<Uuid>,
) -> Result<Vec<MemberView>, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    match workspace_id {
        None if !access.can_tenant_wide(Permission::MemberRead) => {
            return Err(TenancyError::Forbidden);
        }
        Some(ws) if !access.can_in(Permission::MemberRead, ws) => {
            return Err(TenancyError::NotFound);
        }
        _ => {}
    }
    let rows = sqlx::query(
        "SELECT m.id AS membership_id, u.id AS user_id, u.email::text AS email, u.display_name, m.status,
                b.role_key, b.workspace_id
           FROM memberships m
           JOIN users u ON u.id = m.user_id
           JOIN role_bindings b ON b.membership_id = m.id AND b.tenant_id = m.tenant_id
          WHERE m.tenant_id = $1
            AND ($2::uuid IS NULL OR EXISTS (
                  SELECT 1 FROM role_bindings x
                   WHERE x.membership_id = m.id AND (x.workspace_id IS NULL OR x.workspace_id = $2)))
          ORDER BY u.display_name, m.id, b.role_key",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let mut members: Vec<MemberView> = Vec::new();
    for r in rows {
        let membership_id: Uuid = r.try_get("membership_id")?;
        let binding = Binding {
            role: r.try_get("role_key")?,
            workspace_id: r.try_get("workspace_id")?,
        };
        match members.last_mut() {
            Some(last) if last.membership_id == membership_id => last.roles.push(binding),
            _ => members.push(MemberView {
                membership_id,
                user_id: r.try_get("user_id")?,
                email: r.try_get("email")?,
                display_name: r.try_get("display_name")?,
                status: r.try_get("status")?,
                roles: vec![binding],
            }),
        }
    }
    Ok(members)
}
