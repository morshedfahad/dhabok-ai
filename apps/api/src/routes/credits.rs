//! Credits (roadmap step 5, part A): the organization's balance for members
//! with `billing.read`; price settings and adjustments for staff.

use admin::credits::{CreditSettings, TenantCredits};
use axum::Json;
use axum::extract::{Path, Query, State};
use serde::Deserialize;
use tenancy::credits::CreditSummary;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{ClientMeta, RequireSession, auth_state};
use crate::error::ApiError;
use crate::routes::admin::{DENIED, Staff, db_error, request_meta};
use crate::state::AppState;

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PageQuery {
    /// 1 to 100 (default 50).
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

/// Credits to add (positive) or remove (negative).
#[derive(Debug, Deserialize, ToSchema)]
pub struct AdjustRequest {
    /// Decimal string, up to 4 decimals, e.g. `"500"` or `"-20.5"`.
    pub amount: String,
    /// Why (shown to the organization), up to 200 characters.
    pub reason: String,
}

/// The organization's credit balance and history, newest first. Needs
/// `billing.read`.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/credits", tag = "credits",
    params(("tenant_id" = Uuid, Path), PageQuery),
    responses((status = 200, body = CreditSummary), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn tenant_credits(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
    Query(q): Query<PageQuery>,
) -> Result<Json<CreditSummary>, ApiError> {
    let auth = auth_state(&state)?;
    let page = admin::paging(q.limit, q.offset);
    Ok(Json(
        tenancy::credits::summary(&auth.pool, s.user.id, tenant_id, page).await?,
    ))
}

/// The credit price and starting credits. Needs `admin.billing.read`.
#[utoipa::path(get, path = "/api/v1/admin/billing/credits", tag = "credits",
    responses((status = 200, body = CreditSettings), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn get_settings(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<CreditSettings>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    Ok(Json(
        admin::credits::settings(&mut conn, &staff.access).await?,
    ))
}

/// Change the credit price and starting credits. Needs `admin.billing.manage`.
#[utoipa::path(put, path = "/api/v1/admin/billing/credits", tag = "credits", request_body = CreditSettings,
    responses((status = 200, body = CreditSettings), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn update_settings(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Json(body): Json<CreditSettings>,
) -> Result<Json<CreditSettings>, ApiError> {
    let mut tx = auth_state(&state)?
        .admin_pool
        .begin()
        .await
        .map_err(db_error)?;
    let saved =
        admin::credits::update_settings(&mut tx, &staff.access, &body, &request_meta(&meta))
            .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(saved))
}

/// An organization's credits and history. Needs `admin.billing.read`.
#[utoipa::path(get, path = "/api/v1/admin/tenants/{tenant_id}/credits", tag = "credits",
    params(("tenant_id" = Uuid, Path), PageQuery),
    responses((status = 200, body = TenantCredits), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn admin_tenant_credits(
    State(state): State<AppState>,
    staff: Staff,
    Path(tenant_id): Path<Uuid>,
    Query(q): Query<PageQuery>,
) -> Result<Json<TenantCredits>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    Ok(Json(
        admin::credits::tenant_credits(
            &mut conn,
            &staff.access,
            tenant_id,
            admin::paging(q.limit, q.offset),
        )
        .await?,
    ))
}

/// Add or remove an organization's credits, with a reason. Needs
/// `admin.billing.manage`. Returns the updated credits.
#[utoipa::path(post, path = "/api/v1/admin/tenants/{tenant_id}/credits", tag = "credits",
    params(("tenant_id" = Uuid, Path)), request_body = AdjustRequest,
    responses((status = 200, body = TenantCredits), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn adjust(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path(tenant_id): Path<Uuid>,
    Json(body): Json<AdjustRequest>,
) -> Result<Json<TenantCredits>, ApiError> {
    let auth = auth_state(&state)?;
    let mut tx = auth.admin_pool.begin().await.map_err(db_error)?;
    admin::credits::adjust(
        &mut tx,
        &staff.access,
        tenant_id,
        &body.amount,
        &body.reason,
        &request_meta(&meta),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    let mut conn = auth.admin_pool.acquire().await.map_err(db_error)?;
    Ok(Json(
        admin::credits::tenant_credits(
            &mut conn,
            &staff.access,
            tenant_id,
            admin::paging(None, None),
        )
        .await?,
    ))
}
