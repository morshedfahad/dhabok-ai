//! Tenants: create, list the caller's, read, and read the audit log.

use serde::Serialize;
use serde_json::json;
use sqlx::{PgConnection, PgPool, Row as _};
use uuid::Uuid;

use crate::access::{Access, Permission};
use crate::audit::{self, Event, EventView};
use crate::context::{self, RequestMeta};
use crate::error::TenancyError;
use crate::slug;

/// A tenant as seen by one of its members.
#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct TenantView {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    pub default_locale: String,
    /// Roles the caller holds tenant-wide.
    pub my_roles: Vec<String>,
}

/// Loads the caller's access or reports the tenant as not found.
pub(crate) async fn require_member(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    user_id: Uuid,
) -> Result<Access, TenancyError> {
    Access::load(conn, tenant_id, user_id)
        .await?
        .ok_or(TenancyError::NotFound)
}

pub(crate) fn validate_name(raw: &str) -> Result<String, TenancyError> {
    let name = raw.trim();
    let len = name.chars().count();
    if (1..=100).contains(&len) && !name.chars().any(char::is_control) {
        Ok(name.to_owned())
    } else {
        Err(TenancyError::field("name", "invalid"))
    }
}

/// Creates a tenant with one default workspace and makes the caller its owner.
///
/// # Errors
/// Validation errors; database errors.
pub async fn create(
    pool: &PgPool,
    actor: Uuid,
    name: &str,
    default_locale: &str,
    meta: &RequestMeta,
) -> Result<TenantView, TenancyError> {
    let name = validate_name(name)?;
    // Any language that is turned on (Admin Portal → Languages).
    let enabled: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM locales WHERE code = $1 AND enabled)")
            .bind(default_locale)
            .fetch_one(pool)
            .await?;
    if !enabled {
        return Err(TenancyError::field("default_locale", "invalid"));
    }
    let tenant_id = Uuid::now_v7();
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;

    let mut candidate = slug::from_name(&name);
    let mut created = false;
    for _ in 0..4 {
        let rows = sqlx::query(
            "INSERT INTO tenants (id, name, slug, default_locale, created_by)
             VALUES ($1, $2, $3, $4, $5) ON CONFLICT (slug) DO NOTHING",
        )
        .bind(tenant_id)
        .bind(&name)
        .bind(&candidate)
        .bind(default_locale)
        .bind(actor)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if rows == 1 {
            created = true;
            break;
        }
        candidate = slug::with_suffix(&candidate);
    }
    if !created {
        return Err(TenancyError::Conflict("slug_taken"));
    }

    let workspace_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO workspaces (id, tenant_id, name, slug, is_default) VALUES ($1, $2, 'General', 'general', true)",
    )
    .bind(workspace_id)
    .bind(tenant_id)
    .execute(&mut *tx)
    .await?;
    let membership_id = Uuid::now_v7();
    sqlx::query("INSERT INTO memberships (id, tenant_id, user_id) VALUES ($1, $2, $3)")
        .bind(membership_id)
        .bind(tenant_id)
        .bind(actor)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO role_bindings (id, tenant_id, workspace_id, membership_id, role_key)
         VALUES ($1, $2, NULL, $3, 'tenant_owner')",
    )
    .bind(Uuid::now_v7())
    .bind(tenant_id)
    .bind(membership_id)
    .execute(&mut *tx)
    .await?;
    // Default bundles (Admin Portal → Bundles) come with every new organization.
    let bundles: Vec<String> = sqlx::query_scalar(
        "INSERT INTO tenant_bundles (tenant_id, bundle_id, source, created_by)
         SELECT $1, id, 'default', $2 FROM bundles WHERE is_default
         RETURNING (SELECT key FROM bundles b WHERE b.id = bundle_id)",
    )
    .bind(tenant_id)
    .bind(actor)
    .fetch_all(&mut *tx)
    .await?;
    crate::credits::grant_starting(&mut tx, tenant_id).await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: None,
            actor_user_id: Some(actor),
            action: "tenant.created",
            target_type: "tenant",
            target_id: Some(tenant_id.to_string()),
            metadata: json!({
                "name": name,
                "default_workspace_id": workspace_id,
                "bundles": bundles,
            }),
        },
        meta,
    )
    .await?;
    tx.commit().await?;
    tracing::info!(tenant_id = %tenant_id, "tenant created");
    Ok(TenantView {
        id: tenant_id,
        name,
        slug: candidate,
        default_locale: default_locale.to_owned(),
        my_roles: vec!["tenant_owner".to_owned()],
    })
}

/// Tenants the caller belongs to (for the tenant switcher).
///
/// # Errors
/// Returns a database error.
pub async fn list_mine(pool: &PgPool, actor: Uuid) -> Result<Vec<TenantView>, TenancyError> {
    let mut tx = context::scoped(pool, actor, None).await?;
    let rows = sqlx::query(
        "SELECT t.id, t.name, t.slug, t.default_locale,
                coalesce(array_agg(b.role_key) FILTER (WHERE b.role_key IS NOT NULL AND b.workspace_id IS NULL), '{}') AS roles
           FROM memberships m
           JOIN tenants t ON t.id = m.tenant_id
      LEFT JOIN role_bindings b ON b.membership_id = m.id AND b.tenant_id = m.tenant_id
          WHERE m.user_id = $1 AND m.status = 'active' AND t.status = 'active'
       GROUP BY t.id ORDER BY t.name",
    )
    .bind(actor)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    rows.into_iter()
        .map(|r| {
            Ok(TenantView {
                id: r.try_get("id")?,
                name: r.try_get("name")?,
                slug: r.try_get("slug")?,
                default_locale: r.try_get("default_locale")?,
                my_roles: r.try_get("roles")?,
            })
        })
        .collect()
}

/// One tenant, for its members.
///
/// # Errors
/// `NotFound` when the caller isn't a member.
pub async fn get(pool: &PgPool, actor: Uuid, tenant_id: Uuid) -> Result<TenantView, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    let row = sqlx::query("SELECT id, name, slug, default_locale FROM tenants WHERE id = $1")
        .bind(tenant_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(TenancyError::NotFound)?;
    tx.commit().await?;
    let mut roles: Vec<String> = access.tenant_roles.into_iter().collect();
    roles.sort();
    Ok(TenantView {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        slug: row.try_get("slug")?,
        default_locale: row.try_get("default_locale")?,
        my_roles: roles,
    })
}

/// The newest audit events (needs `audit.read` tenant-wide).
///
/// # Errors
/// `NotFound` for non-members, `Forbidden` without the permission.
pub async fn audit_log(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    limit: i64,
) -> Result<Vec<EventView>, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    if !access.can_tenant_wide(Permission::AuditRead) {
        return Err(TenancyError::Forbidden);
    }
    let events = audit::list(&mut tx, tenant_id, limit).await?;
    tx.commit().await?;
    Ok(events)
}
