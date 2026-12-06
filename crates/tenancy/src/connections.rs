//! An organization's connected accounts (roadmap step 8, part B): one
//! Google account per organization, connected by an owner
//! (`connection.manage`) and used by the organization's agents through the
//! built-in Google tools. Needs the `tools` module.
//!
//! Tokens arrive and leave sealed: the API seals them with the master key
//! (bound to the organization) before they are stored here.

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgPool;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::access::Permission;
use crate::audit::{self, Event};
use crate::context::{self, RequestMeta};
use crate::error::TenancyError;
use crate::modules::{keys, require_module};
use crate::tenants::require_member;

/// The connected Google account.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct GoogleConnectionView {
    pub google_email: String,
    /// `ok`, or `needs_reconnect` when Google stopped accepting it.
    pub status: String,
    pub connected_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// An organization's connections.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ConnectionsView {
    /// The caller may connect and disconnect.
    pub can_manage: bool,
    pub google: Option<GoogleConnectionView>,
}

/// Sealed tokens for calls.
#[derive(Clone, Debug)]
pub struct SealedGoogle {
    pub refresh: Vec<u8>,
    pub access: Option<Vec<u8>>,
    pub access_expires_at: Option<OffsetDateTime>,
    pub status: String,
}

/// What a new connection stores.
#[derive(Clone, Debug)]
pub struct NewGoogle<'a> {
    pub google_email: &'a str,
    pub scopes: &'a str,
    pub refresh: &'a [u8],
    pub access: &'a [u8],
    pub access_expires_at: OffsetDateTime,
}

/// The organization's connections (any member, with the tools module).
///
/// # Errors
/// `NotFound` for non-members; `ModuleNotEnabled`; database errors.
pub async fn view(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<ConnectionsView, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    require_module(&mut tx, tenant_id, keys::TOOLS).await?;
    let google: Option<(String, String, Option<String>, OffsetDateTime)> = sqlx::query_as(
        "SELECT c.google_email, c.status, u.display_name, c.created_at
           FROM google_connections c LEFT JOIN users u ON u.id = c.connected_by
          WHERE c.tenant_id = $1",
    )
    .bind(tenant_id)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(ConnectionsView {
        can_manage: access.can_tenant_wide(Permission::ConnectionManage),
        google: google.map(|(google_email, status, connected_by_name, created_at)| {
            GoogleConnectionView {
                google_email,
                status,
                connected_by_name,
                created_at,
            }
        }),
    })
}

/// Checks the caller may connect accounts for the organization.
///
/// # Errors
/// `NotFound` for non-members; `Forbidden`; `ModuleNotEnabled`.
pub async fn require_manage(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<(), TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    require_module(&mut tx, tenant_id, keys::TOOLS).await?;
    tx.commit().await?;
    if access.can_tenant_wide(Permission::ConnectionManage) {
        Ok(())
    } else {
        Err(TenancyError::Forbidden)
    }
}

/// Saves (or replaces) the organization's Google connection.
///
/// # Errors
/// As [`require_manage`]; database errors.
pub async fn save_google(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    new: &NewGoogle<'_>,
    meta: &RequestMeta,
) -> Result<(), TenancyError> {
    require_manage(pool, actor, tenant_id).await?;
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    sqlx::query(
        "INSERT INTO google_connections (id, tenant_id, google_email, scopes, refresh_sealed,
                                         access_sealed, access_expires_at, status, connected_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, 'ok', $8)
         ON CONFLICT (tenant_id) DO UPDATE
            SET google_email = EXCLUDED.google_email, scopes = EXCLUDED.scopes,
                refresh_sealed = EXCLUDED.refresh_sealed, access_sealed = EXCLUDED.access_sealed,
                access_expires_at = EXCLUDED.access_expires_at, status = 'ok',
                connected_by = EXCLUDED.connected_by, created_at = now(), updated_at = now()",
    )
    .bind(Uuid::now_v7())
    .bind(tenant_id)
    .bind(new.google_email)
    .bind(new.scopes)
    .bind(new.refresh)
    .bind(new.access)
    .bind(new.access_expires_at)
    .bind(actor)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: None,
            actor_user_id: Some(actor),
            action: "connection.google.connected",
            target_type: "connection",
            target_id: Some("google".to_owned()),
            metadata: json!({ "google_email": new.google_email, "scopes": new.scopes }),
        },
        meta,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Removes the Google connection; returns its sealed refresh token, so the
/// caller can ask Google to forget it.
///
/// # Errors
/// As [`require_manage`]; `NotFound` when there is none.
pub async fn remove_google(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    meta: &RequestMeta,
) -> Result<Vec<u8>, TenancyError> {
    require_manage(pool, actor, tenant_id).await?;
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let removed: Option<(String, Vec<u8>)> = sqlx::query_as(
        "DELETE FROM google_connections WHERE tenant_id = $1 RETURNING google_email, refresh_sealed",
    )
    .bind(tenant_id)
    .fetch_optional(&mut *tx)
    .await?;
    let (email, refresh) = removed.ok_or(TenancyError::NotFound)?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: None,
            actor_user_id: Some(actor),
            action: "connection.google.disconnected",
            target_type: "connection",
            target_id: Some("google".to_owned()),
            metadata: json!({ "google_email": email }),
        },
        meta,
    )
    .await?;
    tx.commit().await?;
    Ok(refresh)
}

/// Refresh token, access token, its expiry, status.
type TokenRow = (Vec<u8>, Option<Vec<u8>>, Option<OffsetDateTime>, String);

/// The organization's sealed Google tokens, for a tool call (no access
/// check: the caller already runs an answer for this organization).
///
/// # Errors
/// Database errors.
pub async fn google_tokens(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<Option<SealedGoogle>, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let row: Option<TokenRow> = sqlx::query_as(
        "SELECT refresh_sealed, access_sealed, access_expires_at, status
           FROM google_connections WHERE tenant_id = $1",
    )
    .bind(tenant_id)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(row.map(
        |(refresh, access, access_expires_at, status)| SealedGoogle {
            refresh,
            access,
            access_expires_at,
            status,
        },
    ))
}

/// Keeps a refreshed access token (and a new refresh token, when Google
/// sent one).
///
/// # Errors
/// Database errors.
pub async fn store_google_access(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    access: &[u8],
    expires_at: OffsetDateTime,
    refresh: Option<&[u8]>,
) -> Result<(), TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    sqlx::query(
        "UPDATE google_connections
            SET access_sealed = $2, access_expires_at = $3,
                refresh_sealed = COALESCE($4, refresh_sealed), status = 'ok', updated_at = now()
          WHERE tenant_id = $1",
    )
    .bind(tenant_id)
    .bind(access)
    .bind(expires_at)
    .bind(refresh)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Marks the connection as needing to be connected again (Google refused
/// its refresh token).
///
/// # Errors
/// Database errors.
pub async fn google_needs_reconnect(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<(), TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    sqlx::query(
        "UPDATE google_connections SET status = 'needs_reconnect', access_sealed = NULL,
                access_expires_at = NULL, updated_at = now()
          WHERE tenant_id = $1",
    )
    .bind(tenant_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}
