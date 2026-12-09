//! Knowledge documents (roadmap step 6, part A).
//!
//! Upload: `POST …/workspaces/{w}/knowledge?name=<file name>` with the
//! file's bytes as the body. The text is read right away (off the async
//! runtime, with a time limit), cut into passages and stored; the original
//! goes to object storage. A file with no readable text is refused, so every
//! stored document is usable.

use std::time::Duration;

use admin::knowledge::KnowledgeSettings;
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse as _, Response};
use infrastructure::storage::ObjectKey;
use platform_core::ErrorCode;
use serde::Deserialize;
use tenancy::TenancyError;
use tenancy::knowledge::{self, DocumentList, DocumentView, ReadDocument};
use utoipa::IntoParams;
use uuid::Uuid;

use crate::auth::{ClientMeta, Limit, RequireSession, auth_state, enforce};
use crate::error::ApiError;
use crate::routes::admin::{DENIED, Staff, db_error, request_meta};
use crate::state::AppState;

/// The largest body the upload route accepts at all: the Admin Portal's
/// highest `max_file_mb` (`admin::knowledge::MAX_FILE_MB`).
pub const UPLOAD_BODY_MAX: usize = 50 * 1024 * 1024;
/// The longest reading a file may take.
const READ_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct UploadQuery {
    /// The file's name; its extension says what kind of file it is.
    pub name: String,
}

fn object_key(
    tenant_id: Uuid,
    workspace_id: Uuid,
    document_id: Uuid,
) -> Result<ObjectKey, ApiError> {
    ObjectKey::workspace(tenant_id, workspace_id, "knowledge", document_id)
        .map_err(|e| ApiError::internal(&e))
}

/// A workspace's documents, and the upload rules. Needs `knowledge.read`.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/knowledge", tag = "knowledge",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path)),
    responses((status = 200, body = DocumentList), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn list_documents(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<DocumentList>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        knowledge::list(&auth.pool, s.user.id, tenant_id, workspace_id).await?,
    ))
}

/// Upload a document (the body is the file). Needs `knowledge.manage`.
/// Refused with `file` errors: `type_not_allowed`, `too_large`,
/// `storage_full`, `unreadable`, `no_text`, `too_much_text`.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/knowledge", tag = "knowledge",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), UploadQuery),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses((status = 201, body = DocumentView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 413, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope), (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn upload_document(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
    Query(q): Query<UploadQuery>,
    body: Bytes,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let actor = s.user.id;
    enforce(
        auth,
        &[Limit {
            key: format!("knowledge-upload:{actor}"),
            max: 60,
            window: Duration::from_secs(60 * 60),
        }],
    )
    .await?;
    let size = i64::try_from(body.len()).unwrap_or(i64::MAX);
    let plan =
        knowledge::check_upload(&auth.pool, actor, tenant_id, workspace_id, &q.name, size).await?;
    let kind = ::knowledge::FileType::from_key(&plan.file_type)
        .ok_or_else(|| ApiError::from(TenancyError::field("file", "type_not_allowed")))?;

    let bytes = body.clone();
    let read = tokio::time::timeout(
        READ_TIMEOUT,
        tokio::task::spawn_blocking(move || {
            ::knowledge::extract(kind, &bytes).map(|text| {
                let passages = ::knowledge::chunks(&text);
                (text.chars().count(), passages)
            })
        }),
    )
    .await;
    let (char_count, passages) = match read {
        Ok(Ok(Ok(done))) => done,
        Ok(Ok(Err(e))) => return Err(TenancyError::field("file", e.code()).into()),
        // The reader crashed on this file, or took too long.
        Ok(Err(_)) | Err(_) => return Err(TenancyError::field("file", "unreadable").into()),
    };

    let key = object_key(tenant_id, workspace_id, plan.document_id)?;
    auth.storage
        .put(&key, body, kind.content_type())
        .await
        .map_err(|e| {
            tracing::error!(error = %e, "storing an upload failed");
            ApiError::new(ErrorCode::ServiceUnavailable)
        })?;
    let stored = knowledge::store(
        &auth.pool,
        actor,
        tenant_id,
        workspace_id,
        &plan,
        &ReadDocument {
            object_key: key.as_str(),
            size_bytes: size,
            char_count,
            passages: &passages,
        },
        &meta.request_meta(),
    )
    .await;
    match stored {
        Ok(view) => Ok((StatusCode::CREATED, Json(view)).into_response()),
        Err(e) => {
            if let Err(err) = auth.storage.delete(&key).await {
                tracing::warn!(error = %err, "removing an unused upload failed");
            }
            Err(e.into())
        }
    }
}

/// Download a document's original. Needs `knowledge.read`.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/knowledge/{document_id}/file", tag = "knowledge",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("document_id" = Uuid, Path)),
    responses((status = 200, description = "The file", content_type = "application/octet-stream", body = Vec<u8>),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn download_document(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, document_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let file = knowledge::file(&auth.pool, s.user.id, tenant_id, workspace_id, document_id).await?;
    let key = object_key(tenant_id, workspace_id, document_id)?;
    let bytes = auth.storage.get(&key).await.map_err(|e| {
        tracing::error!(error = %e, "reading a stored document failed");
        ApiError::new(ErrorCode::ServiceUnavailable)
    })?;
    let content_type = ::knowledge::FileType::from_key(&file.file_type).map_or(
        "application/octet-stream",
        ::knowledge::FileType::content_type,
    );
    let mut res = bytes.into_response();
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(content_type));
    if let Ok(v) = HeaderValue::from_str(&content_disposition(&file.name)) {
        h.insert(header::CONTENT_DISPOSITION, v);
    }
    // Never shown inside the site, only saved.
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'; sandbox"),
    );
    Ok(res)
}

/// `attachment` with the name as plain ASCII and in full (RFC 6266/5987).
pub(crate) fn content_disposition(name: &str) -> String {
    let ascii: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || " .-_()".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let encoded: String = name
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b".-_".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    format!("attachment; filename=\"{ascii}\"; filename*=UTF-8''{encoded}")
}

/// Remove a document. Needs `knowledge.manage`.
#[utoipa::path(delete, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/knowledge/{document_id}", tag = "knowledge",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("document_id" = Uuid, Path)),
    responses((status = 204), (status = 403, body = platform_core::ErrorEnvelope), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn remove_document(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, document_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    let auth = auth_state(&state)?;
    knowledge::remove(
        &auth.pool,
        s.user.id,
        tenant_id,
        workspace_id,
        document_id,
        &meta.request_meta(),
    )
    .await?;
    let key = object_key(tenant_id, workspace_id, document_id)?;
    if let Err(e) = auth.storage.delete(&key).await {
        // The document is gone for everyone; the file is only unreachable.
        tracing::warn!(error = %e, "removing a document's file failed");
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Upload rules for knowledge. Needs `admin.settings.read`.
#[utoipa::path(get, path = "/api/v1/admin/knowledge/settings", tag = "knowledge",
    responses((status = 200, body = KnowledgeSettings), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn get_settings(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<KnowledgeSettings>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    Ok(Json(
        admin::knowledge::settings(&mut conn, &staff.access).await?,
    ))
}

/// Change the upload rules for knowledge. Needs `admin.settings.manage`.
#[utoipa::path(put, path = "/api/v1/admin/knowledge/settings", tag = "knowledge", request_body = KnowledgeSettings,
    responses((status = 200, body = KnowledgeSettings), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn update_settings(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Json(body): Json<KnowledgeSettings>,
) -> Result<Json<KnowledgeSettings>, ApiError> {
    let mut tx = auth_state(&state)?
        .admin_pool
        .begin()
        .await
        .map_err(db_error)?;
    let saved =
        admin::knowledge::update_settings(&mut tx, &staff.access, &body, &request_meta(&meta))
            .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(saved))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_names_are_safe() {
        assert_eq!(
            content_disposition("Policy v2.pdf"),
            "attachment; filename=\"Policy v2.pdf\"; filename*=UTF-8''Policy%20v2.pdf"
        );
        let header = content_disposition("নীতি\".docx");
        assert!(header.starts_with("attachment; filename=\"_____.docx\"; filename*=UTF-8''%E0%A6"));
        assert!(!header.contains("\"\""));
    }
}
