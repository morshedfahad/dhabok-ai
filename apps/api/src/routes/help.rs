//! Help for Dhabok's own users: the help page's content, the contact form,
//! and the staff side of both. Checks and auditing happen in `admin::help`.

use std::time::Duration;

use admin::help::{self, ContactInput, HelpSettings, SupportRequest};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use uuid::Uuid;

use crate::auth::{ClientMeta, Limit, RequireSession, auth_state, enforce};
use crate::error::ApiError;
use crate::routes::admin::{DENIED, Staff, db_error, request_meta};
use crate::state::AppState;

const HOUR: Duration = Duration::from_secs(3600);

/// The help page's questions and answers, support chat box and contact address.
#[utoipa::path(get, path = "/api/v1/help", tag = "help",
    responses((status = 200, body = HelpSettings)))]
pub async fn get_help(State(state): State<AppState>) -> Result<Json<HelpSettings>, ApiError> {
    let mut conn = auth_state(&state)?.pool.acquire().await.map_err(db_error)?;
    Ok(Json(help::read(&mut conn).await.map_err(db_error)?))
}

/// Send a message to the Dhabok team (signed in or not).
#[utoipa::path(post, path = "/api/v1/help/contact", tag = "help", request_body = ContactInput,
    responses((status = 204, description = "Received"), (status = 422, body = platform_core::ErrorEnvelope),
              (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn contact(
    State(state): State<AppState>,
    meta: ClientMeta,
    session: Result<RequireSession, ApiError>,
    Json(body): Json<ContactInput>,
) -> Result<StatusCode, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[Limit {
            key: format!(
                "help-contact:{}",
                meta.ip
                    .map_or_else(|| "unknown".to_owned(), |ip| ip.to_string())
            ),
            max: 5,
            window: HOUR,
        }],
    )
    .await?;
    let user = session.ok().map(|RequireSession(s)| s.user.id);
    let mut conn = auth.pool.acquire().await.map_err(db_error)?;
    help::contact(&mut conn, user, &body).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The help settings. Needs `admin.settings.read`.
#[utoipa::path(get, path = "/api/v1/admin/help", tag = "help",
    responses((status = 200, body = HelpSettings), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn admin_get(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<HelpSettings>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    Ok(Json(help::settings(&mut conn, &staff.access).await?))
}

/// Change the help page. Needs `admin.settings.manage`.
#[utoipa::path(put, path = "/api/v1/admin/help", tag = "help", request_body = HelpSettings,
    responses((status = 200, body = HelpSettings), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn admin_update(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Json(body): Json<HelpSettings>,
) -> Result<Json<HelpSettings>, ApiError> {
    let auth = auth_state(&state)?;
    let mut tx = auth.admin_pool.begin().await.map_err(db_error)?;
    let saved = help::update(&mut tx, &staff.access, &body, &request_meta(&meta)).await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(saved))
}

/// Messages from the contact form, open first. Needs `admin.users.read`.
#[utoipa::path(get, path = "/api/v1/admin/support-requests", tag = "help",
    responses((status = 200, body = [SupportRequest]), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn admin_requests(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<Vec<SupportRequest>>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    Ok(Json(help::requests(&mut conn, &staff.access).await?))
}

/// Mark a contact message handled (`handled`) or open again (`open`).
/// Needs `admin.users.read`.
#[utoipa::path(post, path = "/api/v1/admin/support-requests/{request_id}/{state}", tag = "help",
    params(("request_id" = Uuid, Path), ("state" = String, Path, description = "`handled` or `open`")),
    responses((status = 204, description = "Changed"), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn admin_set_state(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path((request_id, to)): Path<(Uuid, String)>,
) -> Result<StatusCode, ApiError> {
    let handled = match to.as_str() {
        "handled" => true,
        "open" => false,
        _ => return Err(ApiError::new(platform_core::ErrorCode::NotFound)),
    };
    let auth = auth_state(&state)?;
    let mut tx = auth.admin_pool.begin().await.map_err(db_error)?;
    help::set_handled(
        &mut tx,
        &staff.access,
        request_id,
        handled,
        &request_meta(&meta),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}
