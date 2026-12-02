//! Organizations, as platform staff see them.

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Row as _, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::access::{AdminPermission, PlatformAccess};
use crate::audit::{self, Actor};
use crate::error::AdminError;
use crate::{Page, RequestMeta, contains_pattern};

/// One organization.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct AdminTenantView {
    #[schema(value_type = String, format = Uuid)]
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    /// `active` or `suspended`.
    pub status: String,
    pub member_count: i64,
    pub workspace_count: i64,
    #[serde(with = "time::serde::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: OffsetDateTime,
}

/// Organizations whose name or slug contains `query`, newest first.
///
/// # Errors
/// `Forbidden` without `admin.tenants.read`; database errors.
pub async fn list(
    conn: &mut PgConnection,
    access: &PlatformAccess,
    query: Option<&str>,
    (limit, offset): (i64, i64),
) -> Result<Page<AdminTenantView>, AdminError> {
    access.require(AdminPermission::TenantsRead)?;
    let pattern = query.filter(|q| !q.trim().is_empty()).map(contains_pattern);
    let total: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM tenants t WHERE ($1::text IS NULL OR t.name ILIKE $1 OR t.slug ILIKE $1)",
    )
    .bind(pattern.as_deref())
    .fetch_one(&mut *conn)
    .await?;
    let rows = sqlx::query(
        "SELECT t.id, t.name, t.slug, t.status, t.created_at,
                (SELECT count(*) FROM memberships m WHERE m.tenant_id = t.id) AS member_count,
                (SELECT count(*) FROM workspaces w WHERE w.tenant_id = t.id) AS workspace_count
           FROM tenants t
          WHERE ($1::text IS NULL OR t.name ILIKE $1 OR t.slug ILIKE $1)
          ORDER BY t.created_at DESC, t.id DESC LIMIT $2 OFFSET $3",
    )
    .bind(pattern.as_deref())
    .bind(limit)
    .bind(offset)
    .fetch_all(&mut *conn)
    .await?;
    let items = rows
        .iter()
        .map(|r| {
            Ok(AdminTenantView {
                id: r.try_get("id")?,
                name: r.try_get("name")?,
                slug: r.try_get("slug")?,
                status: r.try_get("status")?,
                member_count: r.try_get("member_count")?,
                workspace_count: r.try_get("workspace_count")?,
                created_at: r.try_get("created_at")?,
            })
        })
        .collect::<Result<_, sqlx::Error>>()?;
    Ok(Page { items, total })
}

/// Suspends or reactivates an organization. Members of a suspended
/// organization can't open it (tenancy access requires `active`).
///
/// # Errors
/// `Forbidden` without `admin.tenants.manage`; `Validation`; `NotFound`;
/// database errors.
pub async fn set_status(
    tx: &mut Transaction<'static, Postgres>,
    access: &PlatformAccess,
    tenant_id: Uuid,
    status: &str,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::TenantsManage)?;
    if !matches!(status, "active" | "suspended") {
        return Err(AdminError::Validation {
            field: "status",
            code: "invalid",
        });
    }
    let previous: Option<String> =
        sqlx::query_scalar("SELECT status FROM tenants WHERE id = $1 FOR UPDATE")
            .bind(tenant_id)
            .fetch_optional(&mut **tx)
            .await?;
    let previous = previous.ok_or(AdminError::NotFound)?;
    if previous == status {
        return Ok(());
    }
    sqlx::query("UPDATE tenants SET status = $2 WHERE id = $1")
        .bind(tenant_id)
        .bind(status)
        .execute(&mut **tx)
        .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "admin.tenant.status_changed",
        ("tenant", &tenant_id.to_string()),
        json!({ "from": previous, "to": status }),
        meta,
    )
    .await?;
    Ok(())
}
