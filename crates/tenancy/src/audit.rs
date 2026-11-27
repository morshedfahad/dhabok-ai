//! The tenant audit log: append-only (no UPDATE or DELETE grant, and a
//! trigger), written in the same transaction as the change it records.

use serde::Serialize;
use serde_json::Value;
use sqlx::types::ipnetwork::IpNetwork;
use sqlx::{PgConnection, Row as _};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::context::RequestMeta;

/// One audit record to write.
pub struct Event<'a> {
    pub tenant_id: Uuid,
    pub workspace_id: Option<Uuid>,
    pub actor_user_id: Option<Uuid>,
    pub action: &'a str,
    pub target_type: &'a str,
    pub target_id: Option<String>,
    pub metadata: Value,
}

/// Writes an audit event inside the caller's transaction.
///
/// # Errors
/// Returns a database error (the surrounding change then rolls back too).
pub async fn record(
    conn: &mut PgConnection,
    event: Event<'_>,
    meta: &RequestMeta,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO audit_events
             (id, tenant_id, workspace_id, actor_user_id, action, target_type, target_id, request_id, ip, metadata)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(Uuid::now_v7())
    .bind(event.tenant_id)
    .bind(event.workspace_id)
    .bind(event.actor_user_id)
    .bind(event.action)
    .bind(event.target_type)
    .bind(event.target_id)
    .bind(meta.request_id.as_deref())
    .bind(meta.ip.map(IpNetwork::from))
    .bind(event.metadata)
    .execute(conn)
    .await
    .map(|_| ())
}

/// An audit event as returned to tenant auditors.
#[derive(Debug, Serialize, utoipa::ToSchema)]
pub struct EventView {
    pub id: Uuid,
    pub workspace_id: Option<Uuid>,
    pub actor_user_id: Option<Uuid>,
    pub action: String,
    pub target_type: String,
    pub target_id: Option<String>,
    pub request_id: Option<String>,
    #[schema(value_type = Object)]
    pub metadata: Value,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// Lists the newest audit events for a tenant (caller checks `audit.read`).
///
/// # Errors
/// Returns a database error.
pub async fn list(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    limit: i64,
) -> Result<Vec<EventView>, sqlx::Error> {
    let rows = sqlx::query(
        "SELECT id, workspace_id, actor_user_id, action, target_type, target_id, request_id, metadata, created_at
           FROM audit_events WHERE tenant_id = $1 ORDER BY created_at DESC, id DESC LIMIT $2",
    )
    .bind(tenant_id)
    .bind(limit.clamp(1, 200))
    .fetch_all(conn)
    .await?;
    rows.into_iter()
        .map(|r| {
            Ok(EventView {
                id: r.try_get("id")?,
                workspace_id: r.try_get("workspace_id")?,
                actor_user_id: r.try_get("actor_user_id")?,
                action: r.try_get("action")?,
                target_type: r.try_get("target_type")?,
                target_id: r.try_get("target_id")?,
                request_id: r.try_get("request_id")?,
                metadata: r.try_get("metadata")?,
                created_at: r.try_get("created_at")?,
            })
        })
        .collect()
}
