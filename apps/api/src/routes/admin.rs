//! Platform administration under `/api/v1/admin` (the admin module).
//!
//! Every request needs, in order: a valid session (401), a platform staff
//! role with `admin.access` (403 `forbidden`), and a session that passed
//! two-step verification (403 `mfa_required`, with `details.enrolled`).
//! Each operation then checks its own `admin.*` permission. Database work
//! runs on the separate `dhabok_admin` role.

use admin::audit::AuditEventView;
use admin::roles::RoleView;
use admin::tenants::AdminTenantView;
use admin::users::{AdminUserDetail, AdminUserView};
use admin::{AdminError, AdminPermission, Page, PlatformAccess};
use axum::Json;
use axum::extract::{FromRequestParts, Path, Query, State};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::{IntoResponse as _, Response};
use identity::session::CurrentSession;
use platform_core::ErrorCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{ClientMeta, RequireSession, auth_state};
use crate::error::ApiError;
use crate::routes::auth::UserView;
use crate::state::AppState;

impl From<AdminError> for ApiError {
    fn from(err: AdminError) -> Self {
        match err {
            AdminError::Forbidden => Self::new(ErrorCode::Forbidden),
            AdminError::NotFound => Self::new(ErrorCode::NotFound),
            AdminError::Conflict(reason) => {
                Self::new(ErrorCode::Conflict).with_details(json!({ "reason": reason }))
            }
            AdminError::Validation { field, code } => Self::new(ErrorCode::ValidationFailed)
                .with_details(json!({ "fields": [{ "field": field, "code": code }] })),
            AdminError::Database(e) => Self::internal(&e),
        }
    }
}

pub(crate) fn db_error(e: sqlx::Error) -> ApiError {
    ApiError::internal(&e)
}

/// A request from platform staff with a two-step-verified session.
pub struct Staff {
    pub session: CurrentSession,
    pub access: PlatformAccess,
}

impl FromRequestParts<AppState> for Staff {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let RequireSession(session) = RequireSession::from_request_parts(parts, state).await?;
        let auth = auth_state(state)?;
        let mut conn = auth.admin_pool.acquire().await.map_err(db_error)?;
        let access = PlatformAccess::load(&mut conn, session.user.id)
            .await?
            .filter(|a| a.has(AdminPermission::Access))
            .ok_or(ApiError::new(ErrorCode::Forbidden))?;
        if !session.mfa_verified {
            let enrolled = auth.mfa.status(session.user.id).await?.enrolled;
            return Err(
                ApiError::new(ErrorCode::MfaRequired).with_details(json!({ "enrolled": enrolled }))
            );
        }
        Ok(Self { session, access })
    }
}

pub(crate) fn request_meta(meta: &ClientMeta) -> admin::RequestMeta {
    admin::RequestMeta {
        request_id: crate::request_context::current_request_id().map(|id| id.to_string()),
        ip: meta.ip,
    }
}

/// The signed-in staff member.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct StaffView {
    pub user: UserView,
    /// Platform role keys.
    pub roles: Vec<String>,
    /// Platform permission keys (`admin.*`); the admin app shows only what these allow.
    pub permissions: Vec<String>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListQuery {
    /// Text to search for.
    pub q: Option<String>,
    /// 1 to 200 (default 50).
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct AuditQuery {
    /// Return records older than this record ID.
    pub before: Option<Uuid>,
    /// 1 to 200 (default 50).
    pub limit: Option<i64>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct StatusRequest {
    /// Accounts: `active` or `disabled`. Organizations: `active` or `suspended`.
    pub status: String,
}

/// Paged list of accounts.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct UserPage {
    pub items: Vec<AdminUserView>,
    pub total: i64,
}

/// Paged list of organizations.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct TenantPage {
    pub items: Vec<AdminTenantView>,
    pub total: i64,
}

impl From<Page<AdminUserView>> for UserPage {
    fn from(p: Page<AdminUserView>) -> Self {
        Self {
            items: p.items,
            total: p.total,
        }
    }
}

impl From<Page<AdminTenantView>> for TenantPage {
    fn from(p: Page<AdminTenantView>) -> Self {
        Self {
            items: p.items,
            total: p.total,
        }
    }
}

pub(crate) const DENIED: &str = "Not signed in (401), not staff (403 forbidden), or two-step verification needed (403 mfa_required)";

/// The signed-in staff member and what they may do.
#[utoipa::path(get, path = "/api/v1/admin/me", tag = "admin",
    responses(
        (status = 200, description = "Staff member", body = StaffView),
        (status = 401, description = "Not signed in", body = platform_core::ErrorEnvelope),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn me(staff: Staff) -> Json<StaffView> {
    Json(StaffView {
        user: staff.session.user.into(),
        roles: staff.access.roles.into_iter().collect(),
        permissions: staff.access.permissions.into_iter().collect(),
    })
}

/// Search accounts by email or name. Needs `admin.users.read`.
#[utoipa::path(get, path = "/api/v1/admin/users", tag = "admin", params(ListQuery),
    responses(
        (status = 200, description = "Accounts, newest first", body = UserPage),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn list_users(
    State(state): State<AppState>,
    staff: Staff,
    Query(q): Query<ListQuery>,
) -> Result<Json<UserPage>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    let page = admin::users::list(
        &mut conn,
        &staff.access,
        q.q.as_deref(),
        admin::paging(q.limit, q.offset),
    )
    .await?;
    Ok(Json(page.into()))
}

/// One account with its organizations. Needs `admin.users.read`.
#[utoipa::path(get, path = "/api/v1/admin/users/{user_id}", tag = "admin",
    params(("user_id" = Uuid, Path)),
    responses(
        (status = 200, description = "Account", body = AdminUserDetail),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "No such account", body = platform_core::ErrorEnvelope)))]
pub async fn get_user(
    State(state): State<AppState>,
    staff: Staff,
    Path(user_id): Path<Uuid>,
) -> Result<Json<AdminUserDetail>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    Ok(Json(
        admin::users::get(&mut conn, &staff.access, user_id).await?,
    ))
}

/// Enable or disable an account. Disabling signs it out everywhere.
/// Needs `admin.users.manage` (plus `admin.roles.manage` for staff accounts).
#[utoipa::path(post, path = "/api/v1/admin/users/{user_id}/status", tag = "admin",
    params(("user_id" = Uuid, Path)), request_body = StatusRequest,
    responses(
        (status = 204, description = "Updated"),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "No such account", body = platform_core::ErrorEnvelope),
        (status = 409, description = "Your own account", body = platform_core::ErrorEnvelope),
        (status = 422, description = "Unknown status", body = platform_core::ErrorEnvelope)))]
pub async fn set_user_status(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path(user_id): Path<Uuid>,
    Json(body): Json<StatusRequest>,
) -> Result<Response, ApiError> {
    let mut tx = auth_state(&state)?
        .admin_pool
        .begin()
        .await
        .map_err(db_error)?;
    admin::users::set_status(
        &mut tx,
        &staff.access,
        user_id,
        &body.status,
        &request_meta(&meta),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Search organizations by name or slug. Needs `admin.tenants.read`.
#[utoipa::path(get, path = "/api/v1/admin/tenants", tag = "admin", params(ListQuery),
    responses(
        (status = 200, description = "Organizations, newest first", body = TenantPage),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn list_tenants(
    State(state): State<AppState>,
    staff: Staff,
    Query(q): Query<ListQuery>,
) -> Result<Json<TenantPage>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    let page = admin::tenants::list(
        &mut conn,
        &staff.access,
        q.q.as_deref(),
        admin::paging(q.limit, q.offset),
    )
    .await?;
    Ok(Json(page.into()))
}

/// Suspend or reactivate an organization. Needs `admin.tenants.manage`.
#[utoipa::path(post, path = "/api/v1/admin/tenants/{tenant_id}/status", tag = "admin",
    params(("tenant_id" = Uuid, Path)), request_body = StatusRequest,
    responses(
        (status = 204, description = "Updated"),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "No such organization", body = platform_core::ErrorEnvelope),
        (status = 422, description = "Unknown status", body = platform_core::ErrorEnvelope)))]
pub async fn set_tenant_status(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path(tenant_id): Path<Uuid>,
    Json(body): Json<StatusRequest>,
) -> Result<Response, ApiError> {
    let mut tx = auth_state(&state)?
        .admin_pool
        .begin()
        .await
        .map_err(db_error)?;
    admin::tenants::set_status(
        &mut tx,
        &staff.access,
        tenant_id,
        &body.status,
        &request_meta(&meta),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Every role with its permissions. Needs `admin.roles.read`.
#[utoipa::path(get, path = "/api/v1/admin/roles", tag = "admin",
    responses(
        (status = 200, description = "Roles", body = [RoleView]),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn list_roles(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<Vec<RoleView>>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    Ok(Json(admin::roles::list(&mut conn, &staff.access).await?))
}

/// The platform audit log, newest first. Needs `admin.audit.read`.
#[utoipa::path(get, path = "/api/v1/admin/audit-events", tag = "admin", params(AuditQuery),
    responses(
        (status = 200, description = "Records", body = [AuditEventView]),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn audit_events(
    State(state): State<AppState>,
    staff: Staff,
    Query(q): Query<AuditQuery>,
) -> Result<Json<Vec<AuditEventView>>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    let (limit, _) = admin::paging(q.limit, None);
    Ok(Json(
        admin::audit::list(&mut conn, &staff.access, q.before, limit).await?,
    ))
}
