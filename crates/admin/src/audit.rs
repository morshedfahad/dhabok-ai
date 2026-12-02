//! The append-only platform audit log.

use serde::{Deserialize, Serialize};
use sqlx::types::ipnetwork::IpNetwork;
use sqlx::{PgConnection, Row as _};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::RequestMeta;
use crate::access::{AdminPermission, PlatformAccess};
use crate::error::AdminError;

/// Who did something.
#[derive(Clone, Copy, Debug)]
pub enum Actor {
    Staff(Uuid),
    /// The server command line (for example, creating the first owner).
    CommandLine,
}

/// Records one staff action. Call it inside the transaction that makes the
/// change, so the change and its record commit together.
///
/// # Errors
/// Returns a database error.
pub async fn record(
    conn: &mut PgConnection,
    actor: Actor,
    action: &str,
    target: (&str, &str),
    details: serde_json::Value,
    meta: &RequestMeta,
) -> Result<(), sqlx::Error> {
    let (actor_id, label) = match actor {
        Actor::Staff(id) => (Some(id), "staff"),
        Actor::CommandLine => (None, "cli"),
    };
    sqlx::query(
        "INSERT INTO platform_audit_events
            (id, actor_user_id, actor_label, action, target_type, target_id, details, request_id, ip)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(Uuid::now_v7())
    .bind(actor_id)
    .bind(label)
    .bind(action)
    .bind(target.0)
    .bind(target.1)
    .bind(details)
    .bind(meta.request_id.as_deref())
    .bind(meta.ip.map(IpNetwork::from))
    .execute(conn)
    .await
    .map(|_| ())
}

/// One audit record.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct AuditEventView {
    #[schema(value_type = String, format = Uuid)]
    pub id: Uuid,
    #[schema(value_type = Option<String>, format = Uuid)]
    pub actor_user_id: Option<Uuid>,
    /// The actor's email, when the actor is a staff account.
    pub actor_email: Option<String>,
    /// `staff` or `cli`.
    pub actor_label: String,
    pub action: String,
    pub target_type: Option<String>,
    pub target_id: Option<String>,
    #[schema(value_type = Object)]
    pub details: serde_json::Value,
    pub request_id: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: OffsetDateTime,
}

/// Newest records first. `before` pages backwards by record ID.
///
/// # Errors
/// `Forbidden` without `admin.audit.read`; database errors.
pub async fn list(
    conn: &mut PgConnection,
    access: &PlatformAccess,
    before: Option<Uuid>,
    limit: i64,
) -> Result<Vec<AuditEventView>, AdminError> {
    access.require(AdminPermission::AuditRead)?;
    let rows = sqlx::query(
        "SELECT e.id, e.actor_user_id, u.email::text AS actor_email, e.actor_label, e.action,
                e.target_type, e.target_id, e.details, e.request_id, e.created_at
           FROM platform_audit_events e LEFT JOIN users u ON u.id = e.actor_user_id
          WHERE ($1::uuid IS NULL OR e.id < $1)
          ORDER BY e.id DESC LIMIT $2",
    )
    .bind(before)
    .bind(limit.clamp(1, 200))
    .fetch_all(conn)
    .await?;
    rows.into_iter()
        .map(|r| {
            Ok(AuditEventView {
                id: r.try_get("id")?,
                actor_user_id: r.try_get("actor_user_id")?,
                actor_email: r.try_get("actor_email")?,
                actor_label: r.try_get("actor_label")?,
                action: r.try_get("action")?,
                target_type: r.try_get("target_type")?,
                target_id: r.try_get("target_id")?,
                details: r.try_get("details")?,
                request_id: r.try_get("request_id")?,
                created_at: r.try_get("created_at")?,
            })
        })
        .collect::<Result<_, sqlx::Error>>()
        .map_err(AdminError::from)
}
