//! Creating the first platform owner from the server command line:
//!
//! ```text
//! dhabok-api create-platform-owner --email owner@example.com
//! ```
//!
//! The account must already exist (signed up and email verified), so no
//! password ever passes through the command line or its history. The owner
//! then sets up two-step verification at their next admin sign-in.

use serde_json::json;
use sqlx::{PgPool, Row as _};
use uuid::Uuid;

use crate::RequestMeta;
use crate::audit::{self, Actor};
use crate::error::AdminError;

/// What happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerGrant {
    Granted(Uuid),
    AlreadyOwner(Uuid),
}

/// Grants `platform_owner` to the account with this email. Runs on the
/// owner connection (the command line has no session).
///
/// # Errors
/// `NotFound` when there's no such account; `Conflict` when it's disabled or
/// its email isn't verified; database errors.
pub async fn grant_platform_owner(pool: &PgPool, email: &str) -> Result<OwnerGrant, AdminError> {
    let mut tx = pool.begin().await?;
    let row = sqlx::query(
        "SELECT id, status, email_verified_at IS NOT NULL AS verified
           FROM users WHERE email = $1::citext FOR UPDATE",
    )
    .bind(email.trim())
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(AdminError::NotFound)?;
    let user_id: Uuid = row.try_get("id")?;
    if row.try_get::<String, _>("status")? != "active" {
        return Err(AdminError::Conflict("the account is disabled"));
    }
    if !row.try_get::<bool, _>("verified")? {
        return Err(AdminError::Conflict(
            "the account's email address isn't verified yet",
        ));
    }
    let inserted = sqlx::query(
        "INSERT INTO platform_role_bindings (user_id, role_key, granted_by)
         VALUES ($1, 'platform_owner', 'cli') ON CONFLICT DO NOTHING",
    )
    .bind(user_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if inserted == 0 {
        return Ok(OwnerGrant::AlreadyOwner(user_id));
    }
    audit::record(
        &mut tx,
        Actor::CommandLine,
        "admin.staff_role.granted",
        ("user", &user_id.to_string()),
        json!({ "role": "platform_owner" }),
        &RequestMeta::default(),
    )
    .await?;
    tx.commit().await?;
    Ok(OwnerGrant::Granted(user_id))
}
