//! Platform capabilities, as staff set them up in the Admin Portal
//! (workforce Phase 3). Checks and auditing happen in `admin::capabilities`.

use admin::capabilities::{CapabilityInput, CapabilityView};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse as _, Response};
use uuid::Uuid;

use crate::auth::{ClientMeta, auth_state};
use crate::error::ApiError;
use crate::routes::admin::{DENIED, Staff, db_error, request_meta};
use crate::state::AppState;

/// Every platform capability. Needs `admin.ai.read`.
#[utoipa::path(get, path = "/api/v1/admin/capabilities", tag = "workforce",
    responses((status = 200, body = [CapabilityView]), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn list(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<Vec<CapabilityView>>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    Ok(Json(
        admin::capabilities::list(&mut conn, &staff.access).await?,
    ))
}

/// Add a platform capability. Needs `admin.ai.manage`.
#[utoipa::path(post, path = "/api/v1/admin/capabilities", tag = "workforce", request_body = CapabilityInput,
    responses((status = 201, body = CapabilityView), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 409, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn create(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Json(body): Json<CapabilityInput>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let mut tx = auth.admin_pool.begin().await.map_err(db_error)?;
    let id =
        admin::capabilities::create(&mut tx, &staff.access, &body, &request_meta(&meta)).await?;
    let view = admin::capabilities::get(&mut tx, &staff.access, id).await?;
    tx.commit().await.map_err(db_error)?;
    Ok((StatusCode::CREATED, Json(view)).into_response())
}

/// Change a platform capability (its key stays). Needs `admin.ai.manage`.
#[utoipa::path(put, path = "/api/v1/admin/capabilities/{capability_id}", tag = "workforce", request_body = CapabilityInput,
    params(("capability_id" = Uuid, Path)),
    responses((status = 200, body = CapabilityView), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn update(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path(id): Path<Uuid>,
    Json(body): Json<CapabilityInput>,
) -> Result<Json<CapabilityView>, ApiError> {
    let auth = auth_state(&state)?;
    let mut tx = auth.admin_pool.begin().await.map_err(db_error)?;
    admin::capabilities::update(&mut tx, &staff.access, id, &body, &request_meta(&meta)).await?;
    let view = admin::capabilities::get(&mut tx, &staff.access, id).await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(view))
}
