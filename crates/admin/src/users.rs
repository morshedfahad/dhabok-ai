//! Accounts, as platform staff see them.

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

/// One account in a list.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct AdminUserView {
    #[schema(value_type = String, format = Uuid)]
    pub id: Uuid,
    pub email: String,
    pub display_name: String,
    /// `active` or `disabled`.
    pub status: String,
    pub email_verified: bool,
    pub mfa_enrolled: bool,
    /// Platform staff roles, if any.
    pub platform_roles: Vec<String>,
    #[serde(with = "time::serde::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: OffsetDateTime,
}

/// An organization the account belongs to.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct UserMembershipView {
    #[schema(value_type = String, format = Uuid)]
    pub tenant_id: Uuid,
    pub tenant_name: String,
    pub status: String,
}

/// One account with its organizations and active sessions.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct AdminUserDetail {
    #[serde(flatten)]
    pub user: AdminUserView,
    pub locale: String,
    pub memberships: Vec<UserMembershipView>,
    pub active_sessions: i64,
}

const USER_COLUMNS: &str = "u.id, u.email::text AS email, u.display_name, u.status, u.created_at,
    u.email_verified_at IS NOT NULL AS email_verified,
    EXISTS (SELECT 1 FROM user_mfa_totp m WHERE m.user_id = u.id AND m.confirmed_at IS NOT NULL) AS mfa_enrolled,
    coalesce((SELECT array_agg(b.role_key ORDER BY b.role_key) FROM platform_role_bindings b WHERE b.user_id = u.id),
             '{}') AS platform_roles";

fn view(r: &sqlx::postgres::PgRow) -> Result<AdminUserView, sqlx::Error> {
    Ok(AdminUserView {
        id: r.try_get("id")?,
        email: r.try_get("email")?,
        display_name: r.try_get("display_name")?,
        status: r.try_get("status")?,
        email_verified: r.try_get("email_verified")?,
        mfa_enrolled: r.try_get("mfa_enrolled")?,
        platform_roles: r.try_get("platform_roles")?,
        created_at: r.try_get("created_at")?,
    })
}

/// Accounts whose email or name contains `query`, newest first.
///
/// # Errors
/// `Forbidden` without `admin.users.read`; database errors.
pub async fn list(
    conn: &mut PgConnection,
    access: &PlatformAccess,
    query: Option<&str>,
    (limit, offset): (i64, i64),
) -> Result<Page<AdminUserView>, AdminError> {
    access.require(AdminPermission::UsersRead)?;
    let pattern = query.filter(|q| !q.trim().is_empty()).map(contains_pattern);
    let filter = "($1::text IS NULL OR u.email::text ILIKE $1 OR u.display_name ILIKE $1)";
    let total: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT count(*) FROM users u WHERE {filter}"
    )))
    .bind(pattern.as_deref())
    .fetch_one(&mut *conn)
    .await?;
    // Audited: only constant SQL fragments are formatted in; values are bound.
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {USER_COLUMNS} FROM users u WHERE {filter}
          ORDER BY u.created_at DESC, u.id DESC LIMIT $2 OFFSET $3"
    )))
    .bind(pattern.as_deref())
    .bind(limit)
    .bind(offset)
    .fetch_all(&mut *conn)
    .await?;
    let items = rows.iter().map(view).collect::<Result<_, _>>()?;
    Ok(Page { items, total })
}

/// One account.
///
/// # Errors
/// `Forbidden`, `NotFound`, or a database error.
pub async fn get(
    conn: &mut PgConnection,
    access: &PlatformAccess,
    user_id: Uuid,
) -> Result<AdminUserDetail, AdminError> {
    access.require(AdminPermission::UsersRead)?;
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {USER_COLUMNS}, u.locale,
                (SELECT count(*) FROM sessions s WHERE s.user_id = u.id AND s.revoked_at IS NULL
                    AND s.expires_at > now() AND s.idle_expires_at > now()) AS active_sessions
           FROM users u WHERE u.id = $1"
    )))
    .bind(user_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(AdminError::NotFound)?;
    let memberships = sqlx::query(
        "SELECT t.id, t.name, m.status FROM memberships m JOIN tenants t ON t.id = m.tenant_id
          WHERE m.user_id = $1 ORDER BY t.name",
    )
    .bind(user_id)
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(|r| {
        Ok(UserMembershipView {
            tenant_id: r.try_get("id")?,
            tenant_name: r.try_get("name")?,
            status: r.try_get("status")?,
        })
    })
    .collect::<Result<_, sqlx::Error>>()?;
    Ok(AdminUserDetail {
        user: view(&row)?,
        locale: row.try_get("locale")?,
        memberships,
        active_sessions: row.try_get("active_sessions")?,
    })
}

/// Enables or disables an account. Disabling also signs it out everywhere.
///
/// # Errors
/// `Forbidden` without `admin.users.manage` (and `admin.roles.manage` when
/// the target is staff); `Conflict` for the caller's own account;
/// `Validation` for an unknown status; `NotFound`; database errors.
pub async fn set_status(
    tx: &mut Transaction<'static, Postgres>,
    access: &PlatformAccess,
    user_id: Uuid,
    status: &str,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::UsersManage)?;
    if !matches!(status, "active" | "disabled") {
        return Err(AdminError::Validation {
            field: "status",
            code: "invalid",
        });
    }
    if user_id == access.user_id {
        return Err(AdminError::Conflict(
            "cannot change your own account status",
        ));
    }
    let target_is_staff: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM platform_role_bindings WHERE user_id = $1)",
    )
    .bind(user_id)
    .fetch_one(&mut **tx)
    .await?;
    if target_is_staff {
        access.require(AdminPermission::RolesManage)?;
    }
    let previous: Option<String> =
        sqlx::query_scalar("SELECT status FROM users WHERE id = $1 FOR UPDATE")
            .bind(user_id)
            .fetch_optional(&mut **tx)
            .await?;
    let previous = previous.ok_or(AdminError::NotFound)?;
    if previous == status {
        return Ok(());
    }
    sqlx::query("UPDATE users SET status = $2, updated_at = now() WHERE id = $1")
        .bind(user_id)
        .bind(status)
        .execute(&mut **tx)
        .await?;
    let mut revoked = 0;
    if status == "disabled" {
        revoked = sqlx::query(
            "UPDATE sessions SET revoked_at = now() WHERE user_id = $1 AND revoked_at IS NULL",
        )
        .bind(user_id)
        .execute(&mut **tx)
        .await?
        .rows_affected();
    }
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "admin.user.status_changed",
        ("user", &user_id.to_string()),
        json!({ "from": previous, "to": status, "sessions_revoked": revoked }),
        meta,
    )
    .await?;
    Ok(())
}
