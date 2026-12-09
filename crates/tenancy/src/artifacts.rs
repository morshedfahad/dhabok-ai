//! Artifacts (workforce Phase 8): what the workforce produces and people keep.
//!
//! Each finished task's result becomes a text artifact, with where it came
//! from (goal, task, agent). Members may add text artifacts, upload files,
//! and change either: every change is a new version and old versions stay
//! (append-only). Text lives in the database; files in private object
//! storage, read only through the API and counted against the organization's
//! knowledge storage allowance (Admin Portal → Knowledge). Artifacts are
//! archived, never deleted.
//!
//! Needs `artifact.read` to look and download, `artifact.manage` to add and
//! change. Changes are audited.

use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest as _, Sha256};
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Postgres, Row as _, Transaction};
use time::OffsetDateTime;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::access::{Access, Permission};
use crate::audit::{self, Event};
use crate::context::{self, RequestMeta};
use crate::error::TenancyError;
use crate::modules::{keys, require_module};
use crate::tenants::require_member;

/// Longest text a version may hold (characters).
pub const TEXT_MAX: usize = 200_000;
const NAME_MAX: usize = 200;
const CATEGORY_MAX: usize = 40;
const NOTE_MAX: usize = 500;
/// Most artifacts listed at once.
const LIST_MAX: i64 = 200;

/// The media type for a file name, from its extension. Anything unknown is
/// served as a download (`application/octet-stream`).
#[must_use]
pub fn media_type_of(name: &str) -> &'static str {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "md" | "markdown" => "text/markdown",
        "txt" => "text/plain",
        "csv" => "text/csv",
        "json" => "application/json",
        "pdf" => "application/pdf",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

/// Whether versions of this media type are text (shown and edited inline).
#[must_use]
pub fn is_text(media_type: &str) -> bool {
    media_type.starts_with("text/") || media_type == "application/json"
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn line(field: &'static str, raw: &str, max: usize) -> Result<String, TenancyError> {
    let t = raw.trim();
    if t.is_empty() {
        return Err(TenancyError::field(field, "required"));
    }
    if t.chars().count() > max || t.chars().any(char::is_control) {
        return Err(TenancyError::field(field, "invalid"));
    }
    Ok(t.to_owned())
}

fn note(raw: &str) -> Result<String, TenancyError> {
    let t = raw.trim();
    if t.chars().count() > NOTE_MAX || t.chars().any(char::is_control) {
        return Err(TenancyError::field("note", "invalid"));
    }
    Ok(t.to_owned())
}

fn text_body(raw: &str) -> Result<String, TenancyError> {
    if raw.trim().is_empty() {
        return Err(TenancyError::field("body", "required"));
    }
    if raw.chars().count() > TEXT_MAX
        || raw
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(TenancyError::field("body", "invalid"));
    }
    Ok(raw.to_owned())
}

/// An artifact in a list.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ArtifactView {
    pub id: Uuid,
    pub name: String,
    pub category: String,
    pub media_type: String,
    /// Shown and changed as text.
    pub is_text: bool,
    /// Where it came from, while those exist.
    pub objective_id: Option<Uuid>,
    pub task_id: Option<Uuid>,
    pub agent_id: Option<Uuid>,
    pub agent_name: Option<String>,
    pub current_version: i32,
    /// Size of the current version.
    pub size_bytes: i64,
    /// `active` or `archived`.
    pub status: String,
    pub created_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// One version.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ArtifactVersionView {
    pub version: i32,
    pub size_bytes: i64,
    pub sha256: String,
    pub file_name: Option<String>,
    pub note: String,
    /// A person's name; `None` when an agent's task made it.
    pub created_by_name: Option<String>,
    pub by_agent: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// An artifact with its versions and, for text, the current text.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ArtifactDetail {
    pub artifact: ArtifactView,
    /// Newest first.
    pub versions: Vec<ArtifactVersionView>,
    /// The current text (text artifacts only).
    pub text: Option<String>,
    /// The caller may change it.
    pub can_manage: bool,
    /// Largest file an upload may be (MB).
    pub max_file_mb: i64,
}

/// A workspace's artifacts, newest first.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ArtifactList {
    pub artifacts: Vec<ArtifactView>,
    pub can_manage: bool,
    /// Largest file an upload may be (MB).
    pub max_file_mb: i64,
}

/// Which artifacts to list.
#[derive(Clone, Debug, Default, Deserialize, IntoParams)]
pub struct ArtifactQuery {
    /// Only those from this goal.
    pub objective_id: Option<Uuid>,
    /// Archived ones too.
    #[serde(default)]
    pub archived: bool,
}

/// A new text artifact.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct NewTextArtifact {
    pub name: String,
    /// Free text, such as `document` (default) or `plan`.
    #[serde(default)]
    pub category: Option<String>,
    pub body: String,
}

/// A new version of a text artifact.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct TextVersionInput {
    pub body: String,
    #[serde(default)]
    pub note: String,
    /// The version the change was made from; refused when someone saved
    /// another meanwhile.
    pub base_version: i32,
}

/// Name, category and status.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct ArtifactInput {
    pub name: String,
    #[serde(default)]
    pub category: Option<String>,
    /// `active` (default) or `archived`.
    #[serde(default)]
    pub status: Option<String>,
}

/// Where a version's content is.
#[derive(Clone, Debug)]
pub enum ArtifactContent {
    Text(String),
    /// The object storage key.
    Stored(String),
}

/// A version to download.
#[derive(Clone, Debug)]
pub struct ArtifactFile {
    /// The version's id (object storage keys are built from it).
    pub version_id: Uuid,
    pub content: ArtifactContent,
    pub media_type: String,
    pub file_name: String,
}

/// An upload, checked before its bytes are stored.
#[derive(Clone, Debug)]
pub struct UploadPlan {
    /// A new artifact's id, or the one getting a new version.
    pub artifact_id: Uuid,
    pub version_id: Uuid,
    pub version: i32,
    pub new: bool,
    pub file_name: String,
    pub media_type: String,
}

async fn open(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
) -> Result<(Transaction<'static, Postgres>, Access), TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    if !access.can_in(Permission::ArtifactRead, workspace_id)
        || !crate::workspaces::exists(&mut tx, tenant_id, workspace_id).await?
    {
        return Err(TenancyError::NotFound);
    }
    require_module(&mut tx, tenant_id, keys::WORKFORCE).await?;
    Ok((tx, access))
}

fn require_manage(access: &Access, workspace_id: Uuid) -> Result<(), TenancyError> {
    if access.can_in(Permission::ArtifactManage, workspace_id) {
        Ok(())
    } else {
        Err(TenancyError::Forbidden)
    }
}

const SELECT: &str = "SELECT a.id, a.name, a.category, a.media_type, a.objective_id, a.task_id,
        a.agent_id, g.name AS agent_name, a.current_version, v.size_bytes, a.status,
        u.display_name AS created_by_name, a.created_at, a.updated_at
   FROM artifacts a
   JOIN artifact_versions v ON v.artifact_id = a.id AND v.version = a.current_version
   LEFT JOIN agents g ON g.id = a.agent_id
   LEFT JOIN users u ON u.id = a.created_by
  WHERE a.tenant_id = $1 AND a.workspace_id = $2 ";

fn view(r: &PgRow) -> Result<ArtifactView, sqlx::Error> {
    let media_type: String = r.try_get("media_type")?;
    Ok(ArtifactView {
        id: r.try_get("id")?,
        name: r.try_get("name")?,
        category: r.try_get("category")?,
        is_text: is_text(&media_type),
        media_type,
        objective_id: r.try_get("objective_id")?,
        task_id: r.try_get("task_id")?,
        agent_id: r.try_get("agent_id")?,
        agent_name: r.try_get("agent_name")?,
        current_version: r.try_get("current_version")?,
        size_bytes: r.try_get("size_bytes")?,
        status: r.try_get("status")?,
        created_by_name: r.try_get("created_by_name")?,
        created_at: r.try_get("created_at")?,
        updated_at: r.try_get("updated_at")?,
    })
}

/// A workspace's artifacts, newest first (at most 200).
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn list(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    q: &ArtifactQuery,
) -> Result<ArtifactList, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{SELECT} AND ($3::uuid IS NULL OR a.objective_id = $3)
                  AND ($4 OR a.status = 'active')
          ORDER BY a.updated_at DESC LIMIT $5"
    )))
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(q.objective_id)
    .bind(q.archived)
    .bind(LIST_MAX)
    .fetch_all(&mut *tx)
    .await?;
    let max_file_mb = crate::knowledge::rules(&mut tx).await?.max_file_mb;
    tx.commit().await?;
    Ok(ArtifactList {
        artifacts: rows.iter().map(view).collect::<Result<_, _>>()?,
        can_manage: access.can_in(Permission::ArtifactManage, workspace_id),
        max_file_mb,
    })
}

async fn detail(
    conn: &mut PgConnection,
    access: &Access,
    workspace_id: Uuid,
    id: Uuid,
) -> Result<ArtifactDetail, TenancyError> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!("{SELECT} AND a.id = $3")))
        .bind(access.tenant_id)
        .bind(workspace_id)
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(TenancyError::NotFound)?;
    let artifact = view(&row)?;
    let versions = sqlx::query(
        "SELECT v.version, v.size_bytes, v.sha256, v.file_name, v.note, u.display_name,
                v.created_by_task IS NOT NULL AS by_agent, v.created_at
           FROM artifact_versions v LEFT JOIN users u ON u.id = v.created_by
          WHERE v.tenant_id = $1 AND v.artifact_id = $2 ORDER BY v.version DESC",
    )
    .bind(access.tenant_id)
    .bind(id)
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(|r| {
        Ok(ArtifactVersionView {
            version: r.try_get("version")?,
            size_bytes: r.try_get("size_bytes")?,
            sha256: r.try_get("sha256")?,
            file_name: r.try_get("file_name")?,
            note: r.try_get("note")?,
            created_by_name: r.try_get("display_name")?,
            by_agent: r.try_get("by_agent")?,
            created_at: r.try_get("created_at")?,
        })
    })
    .collect::<Result<Vec<_>, sqlx::Error>>()?;
    let text = if artifact.is_text {
        sqlx::query_scalar(
            "SELECT body FROM artifact_versions
              WHERE tenant_id = $1 AND artifact_id = $2 AND version = $3",
        )
        .bind(access.tenant_id)
        .bind(id)
        .bind(artifact.current_version)
        .fetch_optional(&mut *conn)
        .await?
        .flatten()
    } else {
        None
    };
    let max_file_mb = crate::knowledge::rules(&mut *conn).await?.max_file_mb;
    Ok(ArtifactDetail {
        max_file_mb,
        can_manage: access.can_in(Permission::ArtifactManage, workspace_id),
        artifact,
        versions,
        text,
    })
}

/// An artifact with its versions.
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn get(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    artifact_id: Uuid,
) -> Result<ArtifactDetail, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let d = detail(&mut tx, &access, workspace_id, artifact_id).await?;
    tx.commit().await?;
    Ok(d)
}

/// One version, to download.
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn file(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    artifact_id: Uuid,
    version: i32,
) -> Result<ArtifactFile, TenancyError> {
    let (mut tx, _) = open(pool, actor, tenant_id, workspace_id).await?;
    type FileRow = (
        Uuid,
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let row: Option<FileRow> = sqlx::query_as(
        "SELECT v.id, a.name, a.media_type, v.body, v.storage_key, v.file_name
               FROM artifacts a JOIN artifact_versions v ON v.artifact_id = a.id
              WHERE a.tenant_id = $1 AND a.workspace_id = $2 AND a.id = $3 AND v.version = $4",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(artifact_id)
    .bind(version)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    let (version_id, name, media_type, body, key, file_name) = row.ok_or(TenancyError::NotFound)?;
    let content = match (body, key) {
        (Some(b), _) => ArtifactContent::Text(b),
        (None, Some(k)) => ArtifactContent::Stored(k),
        (None, None) => return Err(TenancyError::NotFound),
    };
    let file_name = file_name.unwrap_or_else(|| {
        if media_type == "text/markdown" && !name.to_ascii_lowercase().ends_with(".md") {
            format!("{name}.md")
        } else {
            name
        }
    });
    Ok(ArtifactFile {
        version_id,
        content,
        media_type,
        file_name,
    })
}

#[allow(clippy::too_many_arguments)]
async fn insert_version(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    artifact_id: Uuid,
    version: i32,
    content: &ArtifactContent,
    size_bytes: i64,
    sha256: &str,
    file_name: Option<&str>,
    by: (Option<Uuid>, Option<Uuid>),
    note: &str,
) -> Result<(), sqlx::Error> {
    let (body, key) = match content {
        ArtifactContent::Text(b) => (Some(b.as_str()), None),
        ArtifactContent::Stored(k) => (None, Some(k.as_str())),
    };
    sqlx::query(
        "INSERT INTO artifact_versions (id, tenant_id, artifact_id, version, body, storage_key,
                                        size_bytes, sha256, file_name, created_by, created_by_task,
                                        note)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)",
    )
    .bind(Uuid::now_v7())
    .bind(tenant_id)
    .bind(artifact_id)
    .bind(version)
    .bind(body)
    .bind(key)
    .bind(size_bytes)
    .bind(sha256)
    .bind(file_name)
    .bind(by.0)
    .bind(by.1)
    .bind(note)
    .execute(conn)
    .await
    .map(|_| ())
}

fn category(raw: Option<&str>) -> Result<String, TenancyError> {
    match raw.map(str::trim).filter(|c| !c.is_empty()) {
        None => Ok("document".to_owned()),
        Some(c) => line("category", c, CATEGORY_MAX),
    }
}

/// Adds a text artifact (version 1).
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`; validation errors (`name`,
/// `category`, `body`).
pub async fn create_text(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    input: &NewTextArtifact,
    meta: &RequestMeta,
) -> Result<ArtifactDetail, TenancyError> {
    let name = line("name", &input.name, NAME_MAX)?;
    let category = category(input.category.as_deref())?;
    let body = text_body(&input.body)?;
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    require_manage(&access, workspace_id)?;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO artifacts (id, tenant_id, workspace_id, name, category, media_type, created_by)
         VALUES ($1, $2, $3, $4, $5, 'text/markdown', $6)",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(&name)
    .bind(&category)
    .bind(actor)
    .execute(&mut *tx)
    .await?;
    insert_version(
        &mut tx,
        tenant_id,
        id,
        1,
        &ArtifactContent::Text(body.clone()),
        i64::try_from(body.len()).unwrap_or(i64::MAX),
        &sha256_hex(body.as_bytes()),
        None,
        (Some(actor), None),
        "",
    )
    .await?;
    record(
        &mut tx,
        actor,
        workspace_id,
        "artifact.created",
        id,
        json!({ "name": name, "version": 1 }),
        meta,
    )
    .await?;
    let d = detail(&mut tx, &access, workspace_id, id).await?;
    tx.commit().await?;
    Ok(d)
}

async fn record(
    tx: &mut Transaction<'static, Postgres>,
    actor: Uuid,
    workspace_id: Uuid,
    action: &'static str,
    id: Uuid,
    metadata: serde_json::Value,
    meta: &RequestMeta,
) -> Result<(), TenancyError> {
    let tenant_id: Uuid = sqlx::query_scalar("SELECT tenant_id FROM artifacts WHERE id = $1")
        .bind(id)
        .fetch_one(&mut **tx)
        .await?;
    audit::record(
        tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action,
            target_type: "artifact",
            target_id: Some(id.to_string()),
            metadata,
        },
        meta,
    )
    .await?;
    Ok(())
}

/// Locks an artifact for a change; returns its media type and current
/// version.
async fn lock(
    tx: &mut Transaction<'static, Postgres>,
    tenant_id: Uuid,
    workspace_id: Uuid,
    id: Uuid,
) -> Result<(String, i32), TenancyError> {
    let row: Option<(String, i32)> = sqlx::query_as(
        "SELECT media_type, current_version FROM artifacts
          WHERE tenant_id = $1 AND workspace_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?;
    row.ok_or(TenancyError::NotFound)
}

/// Saves a new version of a text artifact.
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`; validation errors (`body`,
/// `note`); `Conflict("artifact_changed")` when `base_version` isn't the
/// current one; `Conflict("not_text")` for files.
pub async fn save_text(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    artifact_id: Uuid,
    input: &TextVersionInput,
    meta: &RequestMeta,
) -> Result<ArtifactDetail, TenancyError> {
    let body = text_body(&input.body)?;
    let note = note(&input.note)?;
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    require_manage(&access, workspace_id)?;
    let (media_type, current) = lock(&mut tx, tenant_id, workspace_id, artifact_id).await?;
    if !is_text(&media_type) {
        return Err(TenancyError::Conflict("not_text"));
    }
    if input.base_version != current {
        return Err(TenancyError::Conflict("artifact_changed"));
    }
    let version = current + 1;
    insert_version(
        &mut tx,
        tenant_id,
        artifact_id,
        version,
        &ArtifactContent::Text(body.clone()),
        i64::try_from(body.len()).unwrap_or(i64::MAX),
        &sha256_hex(body.as_bytes()),
        None,
        (Some(actor), None),
        &note,
    )
    .await?;
    sqlx::query(
        "UPDATE artifacts SET current_version = $3, updated_at = now()
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(artifact_id)
    .bind(version)
    .execute(&mut *tx)
    .await?;
    record(
        &mut tx,
        actor,
        workspace_id,
        "artifact.version_added",
        artifact_id,
        json!({ "version": version }),
        meta,
    )
    .await?;
    let d = detail(&mut tx, &access, workspace_id, artifact_id).await?;
    tx.commit().await?;
    Ok(d)
}

/// Checks an upload (a new artifact, or a new version of `existing`) before
/// its bytes are stored: permission, size and the storage allowance.
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`; validation errors on
/// `file`: `required`, `too_large`, `storage_full`.
pub async fn check_upload(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    existing: Option<Uuid>,
    name: &str,
    size_bytes: i64,
) -> Result<UploadPlan, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    require_manage(&access, workspace_id)?;
    let file_name = crate::knowledge::clean_name(name)?;
    let (artifact_id, version, media_type, new) = match existing {
        None => (
            Uuid::now_v7(),
            1,
            media_type_of(&file_name).to_owned(),
            true,
        ),
        Some(id) => {
            let row: Option<(String, i32)> = sqlx::query_as(
                "SELECT media_type, current_version FROM artifacts
                  WHERE tenant_id = $1 AND workspace_id = $2 AND id = $3",
            )
            .bind(tenant_id)
            .bind(workspace_id)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
            let (media, current) = row.ok_or(TenancyError::NotFound)?;
            (id, current + 1, media, false)
        }
    };
    let rules = crate::knowledge::rules(&mut tx).await?;
    let used = crate::knowledge::used_bytes(&mut tx, tenant_id).await?;
    tx.commit().await?;
    if size_bytes <= 0 {
        return Err(TenancyError::field("file", "required"));
    }
    if size_bytes > rules.max_file_mb.saturating_mul(1024 * 1024) {
        return Err(TenancyError::field("file", "too_large"));
    }
    if used.saturating_add(size_bytes) > rules.storage_mb_per_org.saturating_mul(1024 * 1024) {
        return Err(TenancyError::field("file", "storage_full"));
    }
    Ok(UploadPlan {
        artifact_id,
        version_id: Uuid::now_v7(),
        version,
        new,
        file_name,
        media_type,
    })
}

/// Records a stored upload as a new artifact or a new version.
///
/// # Errors
/// As [`check_upload`]; `Conflict("artifact_changed")` when another version
/// was saved meanwhile; database errors.
#[allow(clippy::too_many_arguments)]
pub async fn store_upload(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    plan: &UploadPlan,
    storage_key: &str,
    bytes: &[u8],
    note_text: &str,
    meta: &RequestMeta,
) -> Result<ArtifactDetail, TenancyError> {
    let note = note(note_text)?;
    let size = i64::try_from(bytes.len()).unwrap_or(i64::MAX);
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    require_manage(&access, workspace_id)?;
    // One upload at a time per organization, so the allowance holds.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('knowledge:' || $1::text, 0))")
        .bind(tenant_id)
        .execute(&mut *tx)
        .await?;
    let rules = crate::knowledge::rules(&mut tx).await?;
    let used = crate::knowledge::used_bytes(&mut tx, tenant_id).await?;
    if used.saturating_add(size) > rules.storage_mb_per_org.saturating_mul(1024 * 1024) {
        return Err(TenancyError::field("file", "storage_full"));
    }
    if plan.new {
        let name: String = plan.file_name.chars().take(NAME_MAX).collect();
        sqlx::query(
            "INSERT INTO artifacts (id, tenant_id, workspace_id, name, category, media_type,
                                    created_by)
             VALUES ($1, $2, $3, $4, 'file', $5, $6)",
        )
        .bind(plan.artifact_id)
        .bind(tenant_id)
        .bind(workspace_id)
        .bind(&name)
        .bind(&plan.media_type)
        .bind(actor)
        .execute(&mut *tx)
        .await?;
    } else {
        let (_, current) = lock(&mut tx, tenant_id, workspace_id, plan.artifact_id).await?;
        if current + 1 != plan.version {
            return Err(TenancyError::Conflict("artifact_changed"));
        }
    }
    // Text files become text versions, so they can be read and changed here.
    let content = match std::str::from_utf8(bytes) {
        Ok(s) if is_text(&plan.media_type) && s.chars().count() <= TEXT_MAX => {
            ArtifactContent::Text(s.to_owned())
        }
        _ => ArtifactContent::Stored(storage_key.to_owned()),
    };
    insert_version(
        &mut tx,
        tenant_id,
        plan.artifact_id,
        plan.version,
        &content,
        size,
        &sha256_hex(bytes),
        Some(&plan.file_name),
        (Some(actor), None),
        &note,
    )
    .await?;
    sqlx::query(
        "UPDATE artifacts SET current_version = $3, updated_at = now()
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(plan.artifact_id)
    .bind(plan.version)
    .execute(&mut *tx)
    .await?;
    record(
        &mut tx,
        actor,
        workspace_id,
        if plan.new {
            "artifact.created"
        } else {
            "artifact.version_added"
        },
        plan.artifact_id,
        json!({ "version": plan.version, "size_bytes": size, "file_name": plan.file_name }),
        meta,
    )
    .await?;
    let d = detail(&mut tx, &access, workspace_id, plan.artifact_id).await?;
    tx.commit().await?;
    Ok(d)
}

/// Whether a stored upload ended up in the database instead (text), so the
/// object can be removed.
#[must_use]
pub fn kept_as_text(plan: &UploadPlan, bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes)
        .is_ok_and(|s| is_text(&plan.media_type) && s.chars().count() <= TEXT_MAX)
}

/// Renames, recategorizes or archives an artifact.
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`; validation errors (`name`,
/// `category`, `status`).
pub async fn update(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    artifact_id: Uuid,
    input: &ArtifactInput,
    meta: &RequestMeta,
) -> Result<ArtifactDetail, TenancyError> {
    let name = line("name", &input.name, NAME_MAX)?;
    let category = category(input.category.as_deref())?;
    let status = input.status.as_deref().unwrap_or("active");
    if !matches!(status, "active" | "archived") {
        return Err(TenancyError::field("status", "invalid"));
    }
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    require_manage(&access, workspace_id)?;
    lock(&mut tx, tenant_id, workspace_id, artifact_id).await?;
    sqlx::query(
        "UPDATE artifacts SET name = $3, category = $4, status = $5, updated_at = now()
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(artifact_id)
    .bind(&name)
    .bind(&category)
    .bind(status)
    .execute(&mut *tx)
    .await?;
    record(
        &mut tx,
        actor,
        workspace_id,
        "artifact.updated",
        artifact_id,
        json!({ "name": name, "category": category, "status": status }),
        meta,
    )
    .await?;
    let d = detail(&mut tx, &access, workspace_id, artifact_id).await?;
    tx.commit().await?;
    Ok(d)
}

/// A finished task's result as an artifact (once per task), inside the
/// caller's transaction.
pub(crate) async fn from_task(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    task_id: Uuid,
    output: &str,
) -> Result<(), sqlx::Error> {
    if output.trim().is_empty() {
        return Ok(());
    }
    let id = Uuid::now_v7();
    let inserted = sqlx::query(
        "INSERT INTO artifacts (id, tenant_id, workspace_id, name, category, media_type,
                                objective_id, task_id, agent_id, created_by)
         SELECT $1, t.tenant_id, o.workspace_id, left(t.title, 200), 'result', 'text/markdown',
                t.objective_id, t.id, t.agent_id, o.started_by
           FROM tasks t JOIN objectives o ON o.tenant_id = t.tenant_id AND o.id = t.objective_id
          WHERE t.tenant_id = $2 AND t.id = $3
         ON CONFLICT (task_id) WHERE task_id IS NOT NULL DO NOTHING",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(task_id)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if inserted == 1 {
        let body: String = output.chars().take(TEXT_MAX).collect();
        insert_version(
            conn,
            tenant_id,
            id,
            1,
            &ArtifactContent::Text(body.clone()),
            i64::try_from(body.len()).unwrap_or(i64::MAX),
            &sha256_hex(body.as_bytes()),
            None,
            (None, Some(task_id)),
            "",
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_types_and_hashes() {
        assert_eq!(media_type_of("Plan.MD"), "text/markdown");
        assert_eq!(media_type_of("report.pdf"), "application/pdf");
        assert_eq!(media_type_of("page.html"), "application/octet-stream");
        assert_eq!(media_type_of("noext"), "application/octet-stream");
        assert!(is_text("text/csv") && is_text("application/json"));
        assert!(!is_text("application/pdf"));
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(text_body("  ").is_err());
        assert!(text_body("a\u{0}b").is_err());
        assert!(text_body("line\nline").is_ok());
    }
}
