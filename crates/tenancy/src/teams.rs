//! Teams: groups of members inside one workspace.

use serde::Serialize;
use serde_json::json;
use sqlx::{PgPool, Row as _};
use uuid::Uuid;

use crate::access::Permission;
use crate::audit::{self, Event};
use crate::context::{self, RequestMeta};
use crate::error::TenancyError;
use crate::tenants::{require_member, validate_name};

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct TeamView {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
    pub member_ids: Vec<Uuid>,
}

/// Teams in a workspace (needs `team.read` there).
///
/// # Errors
/// `NotFound` when the workspace isn't readable.
pub async fn list(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
) -> Result<Vec<TeamView>, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    if !access.can_in(Permission::TeamRead, workspace_id) {
        return Err(TenancyError::NotFound);
    }
    let rows = sqlx::query(
        "SELECT t.id, t.workspace_id, t.name,
                coalesce(array_agg(tm.membership_id) FILTER (WHERE tm.membership_id IS NOT NULL), '{}') AS member_ids
           FROM teams t LEFT JOIN team_members tm ON tm.team_id = t.id AND tm.tenant_id = t.tenant_id
          WHERE t.tenant_id = $1 AND t.workspace_id = $2
          GROUP BY t.id ORDER BY t.name",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    rows.into_iter()
        .map(|r| {
            Ok(TeamView {
                id: r.try_get("id")?,
                workspace_id: r.try_get("workspace_id")?,
                name: r.try_get("name")?,
                member_ids: r.try_get("member_ids")?,
            })
        })
        .collect()
}

/// Creates a team (needs `team.manage` in the workspace).
///
/// # Errors
/// `NotFound`, `Forbidden`, validation errors, `Conflict("team_exists")`.
pub async fn create(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    name: &str,
    meta: &RequestMeta,
) -> Result<TeamView, TenancyError> {
    let name = validate_name(name)?;
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    if !access.can_in(Permission::WorkspaceRead, workspace_id)
        || !crate::workspaces::exists(&mut tx, tenant_id, workspace_id).await?
    {
        return Err(TenancyError::NotFound);
    }
    if !access.can_in(Permission::TeamManage, workspace_id) {
        return Err(TenancyError::Forbidden);
    }
    let id = Uuid::now_v7();
    let inserted = sqlx::query(
        "INSERT INTO teams (id, tenant_id, workspace_id, name) VALUES ($1, $2, $3, $4)
         ON CONFLICT (tenant_id, workspace_id, name) DO NOTHING",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(&name)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if inserted == 0 {
        return Err(TenancyError::Conflict("team_exists"));
    }
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "team.created",
            target_type: "team",
            target_id: Some(id.to_string()),
            metadata: json!({ "name": name }),
        },
        meta,
    )
    .await?;
    tx.commit().await?;
    Ok(TeamView {
        id,
        workspace_id,
        name,
        member_ids: vec![],
    })
}

/// Adds a member to a team (needs `team.manage`). The member must be able to
/// reach the workspace (a tenant-wide or workspace binding).
///
/// # Errors
/// `NotFound`, `Forbidden`, validation error `member_not_in_workspace`.
pub async fn add_member(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    team_id: Uuid,
    membership_id: Uuid,
    meta: &RequestMeta,
) -> Result<(), TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    if !access.can_in(Permission::TeamRead, workspace_id) {
        return Err(TenancyError::NotFound);
    }
    let team_here: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM teams WHERE tenant_id = $1 AND workspace_id = $2 AND id = $3)",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(team_id)
    .fetch_one(&mut *tx)
    .await?;
    if !team_here {
        return Err(TenancyError::NotFound);
    }
    if !access.can_in(Permission::TeamManage, workspace_id) {
        return Err(TenancyError::Forbidden);
    }
    let reachable: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM role_bindings
                         WHERE tenant_id = $1 AND membership_id = $2
                           AND (workspace_id IS NULL OR workspace_id = $3))",
    )
    .bind(tenant_id)
    .bind(membership_id)
    .bind(workspace_id)
    .fetch_one(&mut *tx)
    .await?;
    if !reachable {
        return Err(TenancyError::field(
            "membership_id",
            "member_not_in_workspace",
        ));
    }
    sqlx::query(
        "INSERT INTO team_members (tenant_id, workspace_id, team_id, membership_id)
         VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(team_id)
    .bind(membership_id)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "team.member_added",
            target_type: "team",
            target_id: Some(team_id.to_string()),
            metadata: json!({ "membership_id": membership_id }),
        },
        meta,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}
