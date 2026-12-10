//! In-app notifications for the signed-in person, across their
//! organizations, and their email choice. Triggers in the database write
//! them; the worker emails the ones left unread (`email_unread`).

use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row as _};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::context;
use crate::error::TenancyError;

/// One notification.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct Notification {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub tenant_name: String,
    /// `plan_ready`, `goal_done`, `goal_failed`, `approval_waiting` or `visitor_waiting`.
    pub kind: String,
    /// The goal, or the visitor's name.
    pub title: String,
    /// A path in the customer site.
    pub link: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub read_at: Option<OffsetDateTime>,
}

/// The newest notifications and how many are unread.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct NotificationList {
    pub unread: i64,
    pub items: Vec<Notification>,
}

/// Which to mark read; none: all.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct MarkRead {
    #[serde(default)]
    pub ids: Option<Vec<Uuid>>,
}

/// Whether unread notifications are also emailed.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, ToSchema)]
pub struct NotificationSettings {
    pub email: bool,
}

/// The newest `limit` (0 to 100) notifications and the unread count.
///
/// # Errors
/// Database errors.
pub async fn list(pool: &PgPool, user: Uuid, limit: i64) -> Result<NotificationList, TenancyError> {
    let mut tx = context::scoped(pool, user, None).await?;
    let unread: i64 =
        sqlx::query_scalar("SELECT count(*) FROM notifications WHERE read_at IS NULL")
            .fetch_one(&mut *tx)
            .await?;
    let rows = sqlx::query(
        "SELECT id, tenant_id, tenant_name, kind, title, link, created_at, read_at
           FROM notifications ORDER BY created_at DESC LIMIT $1",
    )
    .bind(limit.clamp(0, 100))
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let items = rows
        .iter()
        .map(|r| {
            Ok(Notification {
                id: r.try_get("id")?,
                tenant_id: r.try_get("tenant_id")?,
                tenant_name: r.try_get("tenant_name")?,
                kind: r.try_get("kind")?,
                title: r.try_get("title")?,
                link: r.try_get("link")?,
                created_at: r.try_get("created_at")?,
                read_at: r.try_get("read_at")?,
            })
        })
        .collect::<Result<_, sqlx::Error>>()?;
    Ok(NotificationList { unread, items })
}

/// Marks some (or all) of the person's notifications read.
///
/// # Errors
/// Database errors.
pub async fn mark_read(pool: &PgPool, user: Uuid, input: &MarkRead) -> Result<(), TenancyError> {
    let mut tx = context::scoped(pool, user, None).await?;
    sqlx::query(
        "UPDATE notifications SET read_at = now()
          WHERE read_at IS NULL AND ($1::uuid[] IS NULL OR id = ANY($1))",
    )
    .bind(input.ids.as_deref())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The person's email choice.
///
/// # Errors
/// Database errors.
pub async fn settings(pool: &PgPool, user: Uuid) -> Result<NotificationSettings, TenancyError> {
    let mut tx = context::scoped(pool, user, None).await?;
    let email: Option<bool> = sqlx::query_scalar("SELECT my_notify_email()")
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(NotificationSettings {
        email: email.unwrap_or(true),
    })
}

/// Changes the person's email choice.
///
/// # Errors
/// Database errors.
pub async fn set_settings(
    pool: &PgPool,
    user: Uuid,
    input: NotificationSettings,
) -> Result<NotificationSettings, TenancyError> {
    let mut tx = context::scoped(pool, user, None).await?;
    let email: Option<bool> = sqlx::query_scalar("SELECT set_my_notify_email($1)")
        .bind(input.email)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(NotificationSettings {
        email: email.unwrap_or(input.email),
    })
}

/// Emails notifications left unread for two minutes. Run by the worker.
///
/// # Errors
/// Database errors.
pub async fn email_unread(pool: &PgPool, base_url: &str) -> Result<i32, sqlx::Error> {
    sqlx::query_scalar("SELECT email_notifications($1)")
        .bind(base_url)
        .fetch_one(pool)
        .await
}
