//! Admin Portal: modules, bundles, and what each organization has.

use admin::modules::{AdminModuleView, BundleInput, BundleView, ModuleUpdate, TenantModulesView};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse as _, Response};
use uuid::Uuid;

use crate::auth::ClientMeta;
use crate::error::ApiError;
use crate::routes::admin::{DENIED, Staff, db_error, request_meta};
use crate::routes::admin_settings::{admin_conn, admin_tx};
use crate::state::AppState;

/// The module catalogue. Needs `admin.modules.read`.
#[utoipa::path(get, path = "/api/v1/admin/modules", tag = "admin",
    responses(
        (status = 200, description = "Modules, in order", body = [AdminModuleView]),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn list_modules(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<Vec<AdminModuleView>>, ApiError> {
    let mut conn = admin_conn(&state).await?;
    Ok(Json(
        admin::modules::list_modules(&mut conn, &staff.access).await?,
    ))
}

/// Edit a module's names, description, order, and whether it is switched on.
/// Switching a module off removes it from every organization until it is
/// switched on again. Needs `admin.modules.manage`.
#[utoipa::path(put, path = "/api/v1/admin/modules/{key}", tag = "admin", request_body = ModuleUpdate,
    params(("key" = String, Path)),
    responses(
        (status = 204, description = "Saved"),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "No such module", body = platform_core::ErrorEnvelope),
        (status = 422, description = "Invalid name or description", body = platform_core::ErrorEnvelope)))]
pub async fn update_module(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path(key): Path<String>,
    Json(body): Json<ModuleUpdate>,
) -> Result<Response, ApiError> {
    let mut tx = admin_tx(&state).await?;
    admin::modules::update_module(&mut tx, &staff.access, &key, &body, &request_meta(&meta))
        .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Every bundle. Needs `admin.modules.read`.
#[utoipa::path(get, path = "/api/v1/admin/bundles", tag = "admin",
    responses(
        (status = 200, description = "Bundles: active first", body = [BundleView]),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn list_bundles(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<Vec<BundleView>>, ApiError> {
    let mut conn = admin_conn(&state).await?;
    Ok(Json(
        admin::modules::list_bundles(&mut conn, &staff.access).await?,
    ))
}

/// Create a bundle. Needs `admin.modules.manage`.
#[utoipa::path(post, path = "/api/v1/admin/bundles", tag = "admin", request_body = BundleInput,
    responses(
        (status = 201, description = "Created", body = BundleView),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 409, description = "`key_taken`", body = platform_core::ErrorEnvelope),
        (status = 422, description = "Invalid field", body = platform_core::ErrorEnvelope)))]
pub async fn create_bundle(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Json(body): Json<BundleInput>,
) -> Result<Response, ApiError> {
    let mut tx = admin_tx(&state).await?;
    let id =
        admin::modules::create_bundle(&mut tx, &staff.access, &body, &request_meta(&meta)).await?;
    let view = admin::modules::get_bundle(&mut tx, &staff.access, id).await?;
    tx.commit().await.map_err(db_error)?;
    Ok((StatusCode::CREATED, Json(view)).into_response())
}

/// One bundle. Needs `admin.modules.read`.
#[utoipa::path(get, path = "/api/v1/admin/bundles/{bundle_id}", tag = "admin",
    params(("bundle_id" = Uuid, Path)),
    responses(
        (status = 200, description = "The bundle", body = BundleView),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "No such bundle", body = platform_core::ErrorEnvelope)))]
pub async fn get_bundle(
    State(state): State<AppState>,
    staff: Staff,
    Path(id): Path<Uuid>,
) -> Result<Json<BundleView>, ApiError> {
    let mut conn = admin_conn(&state).await?;
    Ok(Json(
        admin::modules::get_bundle(&mut conn, &staff.access, id).await?,
    ))
}

/// Change a bundle. Organizations that have it get the new set of modules
/// at once. The key can't change. Needs `admin.modules.manage`.
#[utoipa::path(put, path = "/api/v1/admin/bundles/{bundle_id}", tag = "admin", request_body = BundleInput,
    params(("bundle_id" = Uuid, Path)),
    responses(
        (status = 200, description = "Saved", body = BundleView),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "No such bundle", body = platform_core::ErrorEnvelope),
        (status = 422, description = "Invalid field", body = platform_core::ErrorEnvelope)))]
pub async fn update_bundle(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path(id): Path<Uuid>,
    Json(body): Json<BundleInput>,
) -> Result<Json<BundleView>, ApiError> {
    let mut tx = admin_tx(&state).await?;
    admin::modules::update_bundle(&mut tx, &staff.access, id, &body, &request_meta(&meta)).await?;
    let view = admin::modules::get_bundle(&mut tx, &staff.access, id).await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(view))
}

/// An organization's bundles and modules. Needs `admin.tenants.read`.
#[utoipa::path(get, path = "/api/v1/admin/tenants/{tenant_id}/modules", tag = "admin",
    params(("tenant_id" = Uuid, Path)),
    responses(
        (status = 200, description = "What the organization has", body = TenantModulesView),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "No such organization", body = platform_core::ErrorEnvelope)))]
pub async fn tenant_modules(
    State(state): State<AppState>,
    staff: Staff,
    Path(tenant_id): Path<Uuid>,
) -> Result<Json<TenantModulesView>, ApiError> {
    let mut conn = admin_conn(&state).await?;
    Ok(Json(
        admin::modules::tenant_modules(&mut conn, &staff.access, tenant_id).await?,
    ))
}

/// Give an organization a bundle. Needs `admin.tenants.manage`.
#[utoipa::path(put, path = "/api/v1/admin/tenants/{tenant_id}/bundles/{bundle_id}", tag = "admin",
    params(("tenant_id" = Uuid, Path), ("bundle_id" = Uuid, Path)),
    responses(
        (status = 204, description = "Given (or already had it)"),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "No such organization or bundle", body = platform_core::ErrorEnvelope),
        (status = 409, description = "`bundle_archived`", body = platform_core::ErrorEnvelope)))]
pub async fn grant_bundle(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path((tenant_id, bundle_id)): Path<(Uuid, Uuid)>,
) -> Result<Response, ApiError> {
    let mut tx = admin_tx(&state).await?;
    admin::modules::grant_bundle(
        &mut tx,
        &staff.access,
        tenant_id,
        bundle_id,
        &request_meta(&meta),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Take a bundle away from an organization. Needs `admin.tenants.manage`.
#[utoipa::path(delete, path = "/api/v1/admin/tenants/{tenant_id}/bundles/{bundle_id}", tag = "admin",
    params(("tenant_id" = Uuid, Path), ("bundle_id" = Uuid, Path)),
    responses(
        (status = 204, description = "Removed"),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "It doesn't have that bundle", body = platform_core::ErrorEnvelope)))]
pub async fn revoke_bundle(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path((tenant_id, bundle_id)): Path<(Uuid, Uuid)>,
) -> Result<Response, ApiError> {
    let mut tx = admin_tx(&state).await?;
    admin::modules::revoke_bundle(
        &mut tx,
        &staff.access,
        tenant_id,
        bundle_id,
        &request_meta(&meta),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Give an organization one module on its own. Needs `admin.tenants.manage`.
#[utoipa::path(put, path = "/api/v1/admin/tenants/{tenant_id}/modules/{key}", tag = "admin",
    params(("tenant_id" = Uuid, Path), ("key" = String, Path)),
    responses(
        (status = 204, description = "Given (or already had it)"),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "No such organization or module", body = platform_core::ErrorEnvelope)))]
pub async fn grant_module(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path((tenant_id, key)): Path<(Uuid, String)>,
) -> Result<Response, ApiError> {
    let mut tx = admin_tx(&state).await?;
    admin::modules::grant_module(
        &mut tx,
        &staff.access,
        tenant_id,
        &key,
        &request_meta(&meta),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Take a single module away. Modules that come with a bundle stay until
/// the bundle is removed. Needs `admin.tenants.manage`.
#[utoipa::path(delete, path = "/api/v1/admin/tenants/{tenant_id}/modules/{key}", tag = "admin",
    params(("tenant_id" = Uuid, Path), ("key" = String, Path)),
    responses(
        (status = 204, description = "Removed"),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "It doesn't have that module on its own", body = platform_core::ErrorEnvelope)))]
pub async fn revoke_module(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path((tenant_id, key)): Path<(Uuid, String)>,
) -> Result<Response, ApiError> {
    let mut tx = admin_tx(&state).await?;
    admin::modules::revoke_module(
        &mut tx,
        &staff.access,
        tenant_id,
        &key,
        &request_meta(&meta),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
