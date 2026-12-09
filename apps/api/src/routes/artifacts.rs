//! Artifacts and agent memory (workforce Phase 8). Checks and auditing
//! happen in `tenancy::artifacts` and `tenancy::memory`; this layer moves
//! uploaded bytes to and from private object storage.

use std::time::Duration;

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse as _, Response};
use infrastructure::storage::ObjectKey;
use platform_core::ErrorCode;
use serde::{Deserialize, Serialize};
use tenancy::artifacts::{
    self, ArtifactContent, ArtifactDetail, ArtifactInput, ArtifactList, ArtifactQuery,
    NewTextArtifact, TextVersionInput,
};
use tenancy::memory::{self, MemoryList};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{ClientMeta, Limit, RequireSession, auth_state, enforce};
use crate::error::ApiError;
use crate::routes::admin::{DENIED, Staff, db_error};
use crate::routes::knowledge::content_disposition;
use crate::state::AppState;

/// The largest upload body accepted (the Admin Portal's limit applies too).
pub const UPLOAD_BODY_MAX: usize = 50 * 1024 * 1024;

/// An uploaded file's name and an optional note.
#[derive(Debug, Deserialize, IntoParams)]
pub struct UploadQuery {
    /// The file's name; its extension says what kind of file it is.
    pub name: String,
    /// What changed (new versions).
    #[serde(default)]
    pub note: String,
}

fn object_key(
    tenant_id: Uuid,
    workspace_id: Uuid,
    version_id: Uuid,
) -> Result<ObjectKey, ApiError> {
    ObjectKey::workspace(tenant_id, workspace_id, "artifacts", version_id)
        .map_err(|e| ApiError::internal(&e))
}

/// A workspace's artifacts, newest first. Needs `artifact.read`.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/artifacts", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ArtifactQuery),
    responses((status = 200, body = ArtifactList), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn list(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
    Query(q): Query<ArtifactQuery>,
) -> Result<Json<ArtifactList>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        artifacts::list(&auth.pool, s.user.id, tenant_id, workspace_id, &q).await?,
    ))
}

/// Add a text artifact. Needs `artifact.manage`.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/artifacts", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path)), request_body = NewTextArtifact,
    responses((status = 201, body = ArtifactDetail), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn create_text(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<NewTextArtifact>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let d = artifacts::create_text(
        &auth.pool,
        s.user.id,
        tenant_id,
        workspace_id,
        &body,
        &meta.request_meta(),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(d)).into_response())
}

async fn upload(
    state: &AppState,
    meta: &ClientMeta,
    actor: Uuid,
    (tenant_id, workspace_id): (Uuid, Uuid),
    existing: Option<Uuid>,
    q: &UploadQuery,
    body: Bytes,
) -> Result<ArtifactDetail, ApiError> {
    let auth = auth_state(state)?;
    enforce(
        auth,
        &[Limit {
            key: format!("artifact-upload:{actor}"),
            max: 60,
            window: Duration::from_secs(60 * 60),
        }],
    )
    .await?;
    let size = i64::try_from(body.len()).unwrap_or(i64::MAX);
    let plan = artifacts::check_upload(
        &auth.pool,
        actor,
        tenant_id,
        workspace_id,
        existing,
        &q.name,
        size,
    )
    .await?;
    let as_text = artifacts::kept_as_text(&plan, &body);
    let key = object_key(tenant_id, workspace_id, plan.version_id)?;
    if !as_text {
        auth.storage
            .put(&key, body.clone(), "application/octet-stream")
            .await
            .map_err(|e| {
                tracing::error!(error = %e, "storing an artifact failed");
                ApiError::new(ErrorCode::ServiceUnavailable)
            })?;
    }
    let stored = artifacts::store_upload(
        &auth.pool,
        actor,
        tenant_id,
        workspace_id,
        &plan,
        key.as_str(),
        &body,
        &q.note,
        &meta.request_meta(),
    )
    .await;
    if stored.is_err()
        && !as_text
        && let Err(err) = auth.storage.delete(&key).await
    {
        tracing::warn!(error = %err, "removing an unused artifact upload failed");
    }
    Ok(stored?)
}

/// Upload a file as a new artifact (the body is the file). Needs
/// `artifact.manage`. Refused with `file` errors: `required`, `too_large`,
/// `storage_full`.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/artifacts/upload", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), UploadQuery),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses((status = 201, body = ArtifactDetail), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 413, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope), (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn upload_new(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path(ids): Path<(Uuid, Uuid)>,
    Query(q): Query<UploadQuery>,
    body: Bytes,
) -> Result<Response, ApiError> {
    let d = upload(&state, &meta, s.user.id, ids, None, &q, body).await?;
    Ok((StatusCode::CREATED, Json(d)).into_response())
}

/// Upload a file as a new version of an artifact. Needs `artifact.manage`.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/artifacts/{artifact_id}/upload", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("artifact_id" = Uuid, Path), UploadQuery),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses((status = 201, body = ArtifactDetail), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope),
              (status = 413, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn upload_version(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, artifact_id)): Path<(Uuid, Uuid, Uuid)>,
    Query(q): Query<UploadQuery>,
    body: Bytes,
) -> Result<Response, ApiError> {
    let d = upload(
        &state,
        &meta,
        s.user.id,
        (tenant_id, workspace_id),
        Some(artifact_id),
        &q,
        body,
    )
    .await?;
    Ok((StatusCode::CREATED, Json(d)).into_response())
}

/// An artifact with its versions (and its text, for text artifacts).
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/artifacts/{artifact_id}", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("artifact_id" = Uuid, Path)),
    responses((status = 200, body = ArtifactDetail), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn get(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, artifact_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<Json<ArtifactDetail>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        artifacts::get(&auth.pool, s.user.id, tenant_id, workspace_id, artifact_id).await?,
    ))
}

/// Rename, recategorize or archive an artifact. Needs `artifact.manage`.
#[utoipa::path(put, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/artifacts/{artifact_id}", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("artifact_id" = Uuid, Path)),
    request_body = ArtifactInput,
    responses((status = 200, body = ArtifactDetail), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn update(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, artifact_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(body): Json<ArtifactInput>,
) -> Result<Json<ArtifactDetail>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        artifacts::update(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            artifact_id,
            &body,
            &meta.request_meta(),
        )
        .await?,
    ))
}

/// Save a new version of a text artifact. Needs `artifact.manage`.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/artifacts/{artifact_id}/versions", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("artifact_id" = Uuid, Path)),
    request_body = TextVersionInput,
    responses((status = 201, body = ArtifactDetail), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn save_text(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, artifact_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(body): Json<TextVersionInput>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let d = artifacts::save_text(
        &auth.pool,
        s.user.id,
        tenant_id,
        workspace_id,
        artifact_id,
        &body,
        &meta.request_meta(),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(d)).into_response())
}

/// Download one version. Needs `artifact.read`.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/artifacts/{artifact_id}/versions/{version}/file", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("artifact_id" = Uuid, Path), ("version" = i32, Path)),
    responses((status = 200, description = "The file", content_type = "application/octet-stream", body = Vec<u8>),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn download(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, artifact_id, version)): Path<(Uuid, Uuid, Uuid, i32)>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let file = artifacts::file(
        &auth.pool,
        s.user.id,
        tenant_id,
        workspace_id,
        artifact_id,
        version,
    )
    .await?;
    let (mut res, content_type) = match file.content {
        ArtifactContent::Text(text) => (
            text.into_response(),
            HeaderValue::from_static("text/plain; charset=utf-8"),
        ),
        ArtifactContent::Stored(_) => {
            let key = object_key(tenant_id, workspace_id, file.version_id)?;
            let bytes = auth.storage.get(&key).await.map_err(|e| {
                tracing::error!(error = %e, "reading a stored artifact failed");
                ApiError::new(ErrorCode::ServiceUnavailable)
            })?;
            (
                bytes.into_response(),
                HeaderValue::from_static("application/octet-stream"),
            )
        }
    };
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, content_type);
    if let Ok(v) = HeaderValue::from_str(&content_disposition(&file.file_name)) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    // Never shown inside the site, only saved.
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    Ok(res)
}

/// An agent's memory: notes it kept from finished tasks. Needs
/// `memory.manage`.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/agents/{agent_id}/memories", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("agent_id" = Uuid, Path)),
    responses((status = 200, body = MemoryList), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn memories(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, agent_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<Json<MemoryList>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        memory::list(&auth.pool, s.user.id, tenant_id, workspace_id, agent_id).await?,
    ))
}

/// Remove all of an agent's notes. Needs `memory.manage`.
#[utoipa::path(delete, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/agents/{agent_id}/memories", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("agent_id" = Uuid, Path)),
    responses((status = 204), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn forget_all(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, agent_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    let auth = auth_state(&state)?;
    memory::forget(
        &auth.pool,
        s.user.id,
        tenant_id,
        workspace_id,
        agent_id,
        None,
        &meta.request_meta(),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Remove one of an agent's notes. Needs `memory.manage`.
#[utoipa::path(delete, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/agents/{agent_id}/memories/{memory_id}", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("agent_id" = Uuid, Path), ("memory_id" = Uuid, Path)),
    responses((status = 204), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn forget_one(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, agent_id, memory_id)): Path<(Uuid, Uuid, Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    let auth = auth_state(&state)?;
    memory::forget(
        &auth.pool,
        s.user.id,
        tenant_id,
        workspace_id,
        agent_id,
        Some(memory_id),
        &meta.request_meta(),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// How much agent memory one organization keeps (numbers only).
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct MemoryUsage {
    pub tenant_id: Uuid,
    pub tenant_name: String,
    pub memories: i64,
    pub agents: i64,
    pub chars: i64,
}

/// Agent memory per organization: counts and sizes, never content. Needs
/// `admin.ai.read`.
#[utoipa::path(get, path = "/api/v1/admin/workforce/memory", tag = "workforce",
    responses((status = 200, body = [MemoryUsage]), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn admin_memory(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<Vec<MemoryUsage>>, ApiError> {
    staff
        .access
        .require(admin::access::AdminPermission::AiRead)
        .map_err(ApiError::from)?;
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    let rows: Vec<(Uuid, String, i64, i64, i64)> = sqlx::query_as("SELECT * FROM memory_usage()")
        .fetch_all(&mut *conn)
        .await
        .map_err(db_error)?;
    Ok(Json(
        rows.into_iter()
            .map(
                |(tenant_id, tenant_name, memories, agents, chars)| MemoryUsage {
                    tenant_id,
                    tenant_name,
                    memories,
                    agents,
                    chars,
                },
            )
            .collect(),
    ))
}
