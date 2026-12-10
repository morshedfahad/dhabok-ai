//! The signed-in person's notifications and email choice.

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use serde::Deserialize;
use tenancy::notifications::{self, MarkRead, NotificationList, NotificationSettings};
use utoipa::IntoParams;

use crate::auth::{RequireSession, auth_state};
use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Deserialize, IntoParams)]
pub struct ListQuery {
    /// How many to return, 0 to 100 (default 30); 0 gives only the unread count.
    pub limit: Option<i64>,
}

/// The newest notifications and the unread count.
#[utoipa::path(get, path = "/api/v1/notifications", tag = "notifications", params(ListQuery),
    responses((status = 200, body = NotificationList), (status = 401, body = platform_core::ErrorEnvelope)))]
pub async fn list(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Query(q): Query<ListQuery>,
) -> Result<Json<NotificationList>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        notifications::list(&auth.pool, s.user.id, q.limit.unwrap_or(30)).await?,
    ))
}

/// Mark notifications read (`ids`), or all of them.
#[utoipa::path(post, path = "/api/v1/notifications/read", tag = "notifications", request_body = MarkRead,
    responses((status = 204, description = "Marked"), (status = 401, body = platform_core::ErrorEnvelope)))]
pub async fn mark_read(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Json(body): Json<MarkRead>,
) -> Result<StatusCode, ApiError> {
    let auth = auth_state(&state)?;
    notifications::mark_read(&auth.pool, s.user.id, &body).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Whether unread notifications are also emailed.
#[utoipa::path(get, path = "/api/v1/notifications/settings", tag = "notifications",
    responses((status = 200, body = NotificationSettings), (status = 401, body = platform_core::ErrorEnvelope)))]
pub async fn settings(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
) -> Result<Json<NotificationSettings>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(notifications::settings(&auth.pool, s.user.id).await?))
}

/// Switch notification emails on or off.
#[utoipa::path(put, path = "/api/v1/notifications/settings", tag = "notifications", request_body = NotificationSettings,
    responses((status = 200, body = NotificationSettings), (status = 401, body = platform_core::ErrorEnvelope)))]
pub async fn set_settings(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Json(body): Json<NotificationSettings>,
) -> Result<Json<NotificationSettings>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        notifications::set_settings(&auth.pool, s.user.id, body).await?,
    ))
}
