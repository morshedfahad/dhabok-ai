//! Retention: removes rows that have no further use, so tables stay small as
//! traffic grows. Run by the worker every hour. Each delete is batched to
//! keep locks short.
//!
//! Kept: security events and audit events (append-only records).

use sqlx::PgPool;

/// How many rows each statement removes at most per run.
pub const BATCH: i64 = 5_000;

/// Rows removed in one run.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Purged {
    pub sessions: u64,
    pub tokens: u64,
    pub emails: u64,
}

/// Removes, in batches:
/// - sessions that expired or were revoked more than 30 days ago;
/// - verification and reset tokens, and emailed sign-in codes, that expired
///   or were used more than 7 days ago (counted together as `tokens`);
/// - sent or failed emails older than 30 days (their links are already cleared).
///
/// # Errors
/// Returns a database error.
pub async fn purge_expired(pool: &PgPool) -> Result<Purged, sqlx::Error> {
    let sessions = sqlx::query(
        "DELETE FROM sessions WHERE id IN (
             SELECT id FROM sessions
              WHERE expires_at < now() - interval '30 days'
                 OR revoked_at < now() - interval '30 days'
              LIMIT $1)",
    )
    .bind(BATCH)
    .execute(pool)
    .await?
    .rows_affected();
    let tokens = sqlx::query(
        "DELETE FROM auth_tokens WHERE id IN (
             SELECT id FROM auth_tokens
              WHERE expires_at < now() - interval '7 days'
                 OR used_at < now() - interval '7 days'
              LIMIT $1)",
    )
    .bind(BATCH)
    .execute(pool)
    .await?
    .rows_affected()
        + sqlx::query(
            "DELETE FROM sign_in_codes WHERE id IN (
                 SELECT id FROM sign_in_codes
                  WHERE expires_at < now() - interval '7 days'
                     OR used_at < now() - interval '7 days'
                  LIMIT $1)",
        )
        .bind(BATCH)
        .execute(pool)
        .await?
        .rows_affected();
    let emails = sqlx::query(
        "DELETE FROM system_email_outbox WHERE id IN (
             SELECT id FROM system_email_outbox
              WHERE status IN ('sent', 'failed') AND created_at < now() - interval '30 days'
              LIMIT $1)",
    )
    .bind(BATCH)
    .execute(pool)
    .await?
    .rows_affected();
    Ok(Purged {
        sessions,
        tokens,
        emails,
    })
}
