//! Web tools, as staff set them up in the Admin Portal (roadmap step 8,
//! part A). Checks, sealing and auditing happen in `admin::tools`.

use admin::tools::{
    McpFound, McpImport, McpImported, McpServerInput, ToolInput, ToolSettings, ToolView,
};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse as _, Response};
use serde::Deserialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::{ClientMeta, auth_state};
use crate::error::ApiError;
use crate::routes::admin::{DENIED, Staff, db_error, request_meta};
use crate::state::AppState;

/// Every tool (never their secrets). Needs `admin.ai.read`.
#[utoipa::path(get, path = "/api/v1/admin/tools", tag = "tools",
    responses((status = 200, body = [ToolView]), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn list(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<Vec<ToolView>>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    Ok(Json(admin::tools::list(&mut conn, &staff.access).await?))
}

/// Add a tool. Needs `admin.ai.manage`.
#[utoipa::path(post, path = "/api/v1/admin/tools", tag = "tools", request_body = ToolInput,
    responses((status = 201, body = ToolView), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 409, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn create(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Json(body): Json<ToolInput>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let mut tx = auth.admin_pool.begin().await.map_err(db_error)?;
    let id = admin::tools::create(
        &mut tx,
        &staff.access,
        &auth.secrets,
        auth.ai_endpoints,
        &body,
        &request_meta(&meta),
    )
    .await?;
    let view = admin::tools::get(&mut tx, &staff.access, id).await?;
    tx.commit().await.map_err(db_error)?;
    Ok((StatusCode::CREATED, Json(view)).into_response())
}

/// Change a tool. Leave the secret empty to keep the saved one. Needs
/// `admin.ai.manage`.
#[utoipa::path(put, path = "/api/v1/admin/tools/{tool_id}", tag = "tools", request_body = ToolInput,
    params(("tool_id" = Uuid, Path)),
    responses((status = 200, body = ToolView), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn update(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path(id): Path<Uuid>,
    Json(body): Json<ToolInput>,
) -> Result<Json<ToolView>, ApiError> {
    let auth = auth_state(&state)?;
    let mut tx = auth.admin_pool.begin().await.map_err(db_error)?;
    admin::tools::update(
        &mut tx,
        &staff.access,
        &auth.secrets,
        auth.ai_endpoints,
        id,
        &body,
        &request_meta(&meta),
    )
    .await?;
    let view = admin::tools::get(&mut tx, &staff.access, id).await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(view))
}

/// The allowed domains and limits for tool calls. Needs `admin.ai.read`.
#[utoipa::path(get, path = "/api/v1/admin/tools/settings", tag = "tools",
    responses((status = 200, body = ToolSettings), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn get_settings(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<ToolSettings>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    Ok(Json(
        admin::tools::settings(&mut conn, &staff.access).await?,
    ))
}

/// Change the allowed domains and limits. Needs `admin.ai.manage`.
#[utoipa::path(put, path = "/api/v1/admin/tools/settings", tag = "tools", request_body = ToolSettings,
    responses((status = 200, body = ToolSettings), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn update_settings(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Json(body): Json<ToolSettings>,
) -> Result<Json<ToolSettings>, ApiError> {
    let mut tx = auth_state(&state)?
        .admin_pool
        .begin()
        .await
        .map_err(db_error)?;
    let saved =
        admin::tools::update_settings(&mut tx, &staff.access, &body, &request_meta(&meta)).await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(saved))
}

/// An MCP server to read tools from, and the key prefix to show.
#[derive(Debug, Deserialize, ToSchema)]
pub struct McpDiscover {
    #[serde(flatten)]
    pub server: McpServerInput,
    /// Starts each tool's key, e.g. `github`.
    #[serde(default)]
    pub prefix: String,
}

/// The tools an MCP server offers. The server must be on the allowed
/// domains. Needs `admin.ai.manage`.
#[utoipa::path(post, path = "/api/v1/admin/tools/mcp/discover", tag = "tools", request_body = McpDiscover,
    responses((status = 200, body = [McpFound]), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn mcp_discover(
    State(state): State<AppState>,
    staff: Staff,
    Json(body): Json<McpDiscover>,
) -> Result<Json<Vec<McpFound>>, ApiError> {
    let auth = auth_state(&state)?;
    let mut conn = auth.admin_pool.acquire().await.map_err(db_error)?;
    let found = admin::tools::mcp_discover(
        &mut conn,
        &staff.access,
        auth.ai_endpoints,
        &body.server,
        &body.prefix,
    )
    .await?;
    Ok(Json(found.into_iter().map(|(_, f)| f).collect()))
}

/// Adds the chosen tools of an MCP server, switched off. Needs
/// `admin.ai.manage`.
#[utoipa::path(post, path = "/api/v1/admin/tools/mcp/import", tag = "tools", request_body = McpImport,
    responses((status = 201, body = McpImported), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn mcp_import(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Json(body): Json<McpImport>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    // Read the server first, outside the transaction.
    let found = {
        let mut conn = auth.admin_pool.acquire().await.map_err(db_error)?;
        admin::tools::mcp_discover(
            &mut conn,
            &staff.access,
            auth.ai_endpoints,
            &body.server,
            &body.prefix,
        )
        .await?
    };
    let mut tx = auth.admin_pool.begin().await.map_err(db_error)?;
    let done = admin::tools::mcp_import(
        &mut tx,
        &staff.access,
        &auth.secrets,
        auth.ai_endpoints,
        &body,
        &found,
        &request_meta(&meta),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok((StatusCode::CREATED, Json(done)).into_response())
}
