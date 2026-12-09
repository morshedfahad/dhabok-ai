//! Server-side sessions (ADR-002).
//!
//! The browser holds a random session token in an HttpOnly cookie and a
//! separate CSRF token. The database stores only SHA-256 hashes of both.
//! Sessions have an idle timeout (extended on use) and an absolute lifetime,
//! and can be revoked at once.

use std::net::IpAddr;
use std::time::Duration;

use sqlx::types::ipnetwork::IpNetwork;
use sqlx::{PgConnection, PgPool, Row as _};
use uuid::Uuid;

use crate::error::IdentityError;
use crate::token;

/// Session lifetimes.
#[derive(Clone, Copy, Debug)]
pub struct SessionPolicy {
    /// Signed out after this long without activity.
    pub idle: Duration,
    /// Signed out after this long regardless of activity.
    pub absolute: Duration,
}

impl Default for SessionPolicy {
    fn default() -> Self {
        Self {
            idle: Duration::from_secs(7 * 24 * 3600),
            absolute: Duration::from_secs(30 * 24 * 3600),
        }
    }
}

/// A new session. The plain tokens go to the browser once and are never stored.
pub struct IssuedSession {
    pub session_id: Uuid,
    pub token: String,
    pub csrf_token: String,
    pub max_age: Duration,
}

impl std::fmt::Debug for IssuedSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IssuedSession")
            .field("session_id", &self.session_id)
            .finish_non_exhaustive()
    }
}

/// The signed-in user, as seen by request handlers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CurrentUser {
    pub id: Uuid,
    pub email: String,
    pub display_name: String,
    pub locale: String,
    pub email_verified: bool,
}

/// An authenticated request's session.
#[derive(Clone, Debug)]
pub struct CurrentSession {
    pub session_id: Uuid,
    pub user: CurrentUser,
    pub csrf_hash: Vec<u8>,
    pub mfa_verified: bool,
    /// The account has an authenticator app set up, so every session must
    /// pass two-step verification before using the site.
    pub mfa_enrolled: bool,
}

impl CurrentSession {
    /// Two-step verification is set up but this session hasn't passed it.
    #[must_use]
    pub const fn mfa_pending(&self) -> bool {
        self.mfa_enrolled && !self.mfa_verified
    }
}

impl CurrentSession {
    /// Constant-time check of the CSRF token sent with a state-changing request.
    #[must_use]
    pub fn csrf_matches(&self, presented: &str) -> bool {
        token::looks_valid(presented) && token::matches(presented, &self.csrf_hash)
    }
}

fn secs(d: Duration) -> f64 {
    d.as_secs_f64()
}

/// Creates a session for a user.
///
/// # Errors
/// Returns a database error.
pub async fn create(
    conn: &mut PgConnection,
    user_id: Uuid,
    ip: Option<IpAddr>,
    user_agent: Option<&str>,
    policy: SessionPolicy,
) -> Result<IssuedSession, IdentityError> {
    let session_token = token::generate();
    let csrf = token::generate();
    let id = Uuid::now_v7();
    let user_agent = user_agent.map(|ua| ua.chars().take(512).collect::<String>());
    sqlx::query(
        "INSERT INTO sessions (id, user_id, token_hash, csrf_hash, idle_expires_at, expires_at, ip, user_agent)
         VALUES ($1, $2, $3, $4, now() + make_interval(secs => $5), now() + make_interval(secs => $6), $7, $8)",
    )
    .bind(id)
    .bind(user_id)
    .bind(&session_token.hash)
    .bind(&csrf.hash)
    .bind(secs(policy.idle))
    .bind(secs(policy.absolute))
    .bind(ip.map(IpNetwork::from))
    .bind(user_agent)
    .execute(conn)
    .await?;
    Ok(IssuedSession {
        session_id: id,
        token: session_token.plain,
        csrf_token: csrf.plain,
        max_age: policy.absolute,
    })
}

/// Resolves a session token to the signed-in user and extends the idle timeout.
///
/// # Errors
/// `Unauthenticated` for unknown, revoked or expired sessions and disabled users.
pub async fn authenticate(
    pool: &PgPool,
    session_token: &str,
    policy: SessionPolicy,
) -> Result<CurrentSession, IdentityError> {
    if !token::looks_valid(session_token) {
        return Err(IdentityError::Unauthenticated);
    }
    // One indexed read returns the session and its user together.
    let row = sqlx::query(
        "SELECT s.id, s.user_id, s.csrf_hash, s.mfa_verified_at IS NOT NULL AS mfa_verified,
                s.last_seen_at < now() - interval '60 seconds' AS needs_touch,
                u.email::text AS email, u.display_name, u.locale,
                u.email_verified_at IS NOT NULL AS verified,
                EXISTS (SELECT 1 FROM user_mfa_totp m
                         WHERE m.user_id = s.user_id AND m.confirmed_at IS NOT NULL) AS mfa_enrolled
           FROM sessions s JOIN users u ON u.id = s.user_id
          WHERE s.token_hash = $1 AND s.revoked_at IS NULL
            AND s.expires_at > now() AND s.idle_expires_at > now()
            AND u.status = 'active'",
    )
    .bind(token::hash(session_token))
    .fetch_optional(pool)
    .await?
    .ok_or(IdentityError::Unauthenticated)?;

    let session_id: Uuid = row.try_get("id")?;
    // Slide the idle expiry at most once a minute, so busy users don't cause
    // a database write on every request. Never past the absolute expiry.
    if row.try_get::<bool, _>("needs_touch")? {
        sqlx::query(
            "UPDATE sessions
                SET last_seen_at = now(),
                    idle_expires_at = LEAST(expires_at, now() + make_interval(secs => $2))
              WHERE id = $1 AND revoked_at IS NULL",
        )
        .bind(session_id)
        .bind(secs(policy.idle))
        .execute(pool)
        .await?;
    }
    Ok(CurrentSession {
        session_id,
        user: CurrentUser {
            id: row.try_get("user_id")?,
            email: row.try_get("email")?,
            display_name: row.try_get("display_name")?,
            locale: row.try_get("locale")?,
            email_verified: row.try_get("verified")?,
        },
        csrf_hash: row.try_get("csrf_hash")?,
        mfa_verified: row.try_get("mfa_verified")?,
        mfa_enrolled: row.try_get("mfa_enrolled")?,
    })
}

/// Loads a user's public profile.
///
/// # Errors
/// Returns a database error.
pub async fn load_user(pool: &PgPool, user_id: Uuid) -> Result<Option<CurrentUser>, sqlx::Error> {
    let row = sqlx::query(
        "SELECT id, email::text AS email, display_name, locale, email_verified_at IS NOT NULL AS verified
           FROM users WHERE id = $1",
    )
    .bind(user_id)
    .fetch_optional(pool)
    .await?;
    row.map(|r| {
        Ok(CurrentUser {
            id: r.try_get("id")?,
            email: r.try_get("email")?,
            display_name: r.try_get("display_name")?,
            locale: r.try_get("locale")?,
            email_verified: r.try_get("verified")?,
        })
    })
    .transpose()
}

/// Revokes one session.
///
/// # Errors
/// Returns a database error.
pub async fn revoke(pool: &PgPool, session_id: Uuid) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE sessions SET revoked_at = now() WHERE id = $1 AND revoked_at IS NULL")
        .bind(session_id)
        .execute(pool)
        .await
        .map(|_| ())
}

/// Revokes every session of a user, optionally keeping one.
///
/// # Errors
/// Returns a database error.
pub async fn revoke_all(
    conn: &mut PgConnection,
    user_id: Uuid,
    except: Option<Uuid>,
) -> Result<u64, sqlx::Error> {
    sqlx::query(
        "UPDATE sessions SET revoked_at = now()
          WHERE user_id = $1 AND revoked_at IS NULL AND ($2::uuid IS NULL OR id <> $2)",
    )
    .bind(user_id)
    .bind(except)
    .execute(conn)
    .await
    .map(|r| r.rows_affected())
}
