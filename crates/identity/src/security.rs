//! Account security events (append-only; threat AUTH-9): sign-ins, failures,
//! sign-outs, verification and password resets. Written best-effort: a
//! failure to record is logged but never blocks the user's request.

use std::net::IpAddr;

use sqlx::PgPool;
use sqlx::types::ipnetwork::IpNetwork;
use uuid::Uuid;

/// Who made a request, for session records and security events.
#[derive(Clone, Debug, Default)]
pub struct ClientInfo {
    pub ip: Option<IpAddr>,
    pub user_agent: Option<String>,
    pub request_id: Option<String>,
}

pub mod actions {
    pub const SIGN_IN: &str = "auth.sign_in";
    pub const SIGN_OUT: &str = "auth.sign_out";
    pub const EMAIL_VERIFIED: &str = "auth.email_verified";
    pub const PASSWORD_RESET: &str = "auth.password_reset";
    pub const GOOGLE_SIGN_IN: &str = "auth.google_sign_in";
    pub const GOOGLE_LINKED: &str = "auth.google_linked";
    pub const EMAIL_CODE_SIGN_IN: &str = "auth.email_code_sign_in";
}

/// Records one event.
pub async fn record(
    pool: &PgPool,
    user_id: Option<Uuid>,
    action: &str,
    success: bool,
    client: &ClientInfo,
) {
    let result = sqlx::query(
        "INSERT INTO security_events (id, user_id, action, outcome, request_id, ip, user_agent)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(Uuid::now_v7())
    .bind(user_id)
    .bind(action)
    .bind(if success { "success" } else { "failure" })
    .bind(client.request_id.as_deref())
    .bind(client.ip.map(IpNetwork::from))
    .bind(client.user_agent.as_deref())
    .execute(pool)
    .await;
    if let Err(err) = result {
        tracing::error!(error = %err, action, "could not record security event");
    }
}
