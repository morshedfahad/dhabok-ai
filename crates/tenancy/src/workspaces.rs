//! Workspaces inside a tenant.

use serde::Serialize;
use serde_json::json;
use sqlx::{PgConnection, PgPool, Row as _};
use uuid::Uuid;

use crate::access::Permission;
use crate::audit::{self, Event};
use crate::context::{self, RequestMeta};
use crate::error::TenancyError;
use crate::slug;
use crate::tenants::{require_member, validate_name};

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct WorkspaceView {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    pub is_default: bool,
}

fn view(r: &sqlx::postgres::PgRow) -> Result<WorkspaceView, sqlx::Error> {
    Ok(WorkspaceView {
        id: r.try_get("id")?,
        name: r.try_get("name")?,
        slug: r.try_get("slug")?,
        is_default: r.try_get("is_default")?,
    })
}

/// True when the workspace exists in the tenant.
pub(crate) async fn exists(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    workspace_id: Uuid,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM workspaces WHERE tenant_id = $1 AND id = $2)")
        .bind(tenant_id)
        .bind(workspace_id)
        .fetch_one(conn)
        .await
}

/// Workspaces the caller can read.
///
/// # Errors
/// `NotFound` for non-members.
pub async fn list(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<Vec<WorkspaceView>, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    let only: Option<Vec<Uuid>> = access.workspaces_with(Permission::WorkspaceRead);
    let rows = sqlx::query(
        "SELECT id, name, slug, is_default FROM workspaces
          WHERE tenant_id = $1 AND ($2::uuid[] IS NULL OR id = ANY($2))
          ORDER BY is_default DESC, name",
    )
    .bind(tenant_id)
    .bind(only)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    rows.iter()
        .map(view)
        .collect::<Result<_, _>>()
        .map_err(Into::into)
}

/// One workspace the caller can read.
///
/// # Errors
/// `NotFound` when missing or not readable by the caller.
pub async fn get(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
) -> Result<WorkspaceView, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    if !access.can_in(Permission::WorkspaceRead, workspace_id) {
        return Err(TenancyError::NotFound);
    }
    let row = sqlx::query(
        "SELECT id, name, slug, is_default FROM workspaces WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(TenancyError::NotFound)?;
    tx.commit().await?;
    Ok(view(&row)?)
}

/// Creates a workspace (needs `workspace.create` tenant-wide).
///
/// # Errors
/// `NotFound` for non-members, `Forbidden` without the permission, validation errors.
pub async fn create(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    name: &str,
    meta: &RequestMeta,
) -> Result<WorkspaceView, TenancyError> {
    let name = validate_name(name)?;
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    if !access.can_tenant_wide(Permission::WorkspaceCreate) {
        return Err(TenancyError::Forbidden);
    }
    let id = Uuid::now_v7();
    let mut candidate = slug::from_name(&name);
    for attempt in 0..4 {
        let rows = sqlx::query(
            "INSERT INTO workspaces (id, tenant_id, name, slug) VALUES ($1, $2, $3, $4)
             ON CONFLICT (tenant_id, slug) DO NOTHING",
        )
        .bind(id)
        .bind(tenant_id)
        .bind(&name)
        .bind(&candidate)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if rows == 1 {
            break;
        }
        if attempt == 3 {
            return Err(TenancyError::Conflict("slug_taken"));
        }
        candidate = slug::with_suffix(&candidate);
    }
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(id),
            actor_user_id: Some(actor),
            action: "workspace.created",
            target_type: "workspace",
            target_id: Some(id.to_string()),
            metadata: json!({ "name": name }),
        },
        meta,
    )
    .await?;
    tx.commit().await?;
    Ok(WorkspaceView {
        id,
        name,
        slug: candidate,
        is_default: false,
    })
}
