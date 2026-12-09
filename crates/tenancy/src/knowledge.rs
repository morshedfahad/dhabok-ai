//! Knowledge documents (roadmap step 6, part A).
//!
//! People upload documents to a workspace. The text is read once, at
//! upload, and kept as passages with a full-text index; the original stays
//! in object storage. Agents set to use knowledge get the passages that best
//! match each question ([`search`]).
//!
//! Uploading is two steps around the slow work, so no transaction is held
//! while a file is read or stored:
//! 1. [`check_upload`]: access, file kind, size and the organization's
//!    storage allowance;
//! 2. [`store`]: the document and its passages (the allowance is checked
//!    again, under a lock).
//!
//! Needs the `knowledge` module; `knowledge.read` in the workspace to look,
//! `knowledge.manage` to add or remove. Changes are audited.

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, PgPool, Row as _};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::access::{Access, Permission};
use crate::audit::{self, Event};
use crate::context::{self, RequestMeta};
use crate::error::TenancyError;
use crate::modules::{keys, require_module};
use crate::tenants::require_member;

/// How many passages an agent gets for one question, at most.
pub const SEARCH_LIMIT: i64 = 5;
const NAME_MAX: usize = 200;

/// Upload rules, from the `knowledge` setting (Admin Portal).
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema, PartialEq, Eq)]
pub struct KnowledgeRules {
    /// Allowed kinds: `txt`, `md`, `csv`, `pdf`, `docx`.
    pub file_types: Vec<String>,
    pub max_file_mb: i64,
    pub storage_mb_per_org: i64,
}

/// A document in the list.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct DocumentView {
    pub id: Uuid,
    pub name: String,
    pub file_type: String,
    pub size_bytes: i64,
    pub passage_count: i32,
    pub uploaded_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// Every passage can be found by meaning (has a vector from the current
    /// embedding model). Always false while meaning search is off.
    pub meaning_ready: bool,
}

/// A workspace's documents and the upload rules.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct DocumentList {
    pub documents: Vec<DocumentView>,
    /// The caller may upload and remove.
    pub can_manage: bool,
    /// What the whole organization stores now (bytes).
    pub used_bytes: i64,
    pub rules: KnowledgeRules,
    /// An embedding model is set up, so documents are also found by meaning.
    pub meaning_search: bool,
}

/// An accepted upload, to read and then [`store`].
#[derive(Clone, Debug)]
pub struct UploadPlan {
    pub document_id: Uuid,
    pub name: String,
    pub file_type: String,
}

/// A document's text, read and cut into passages.
#[derive(Clone, Debug)]
pub struct ReadDocument<'a> {
    pub object_key: &'a str,
    pub size_bytes: i64,
    pub char_count: usize,
    pub passages: &'a [String],
}

/// A passage that matched a question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Passage {
    pub id: Uuid,
    pub document_id: Uuid,
    pub document_name: String,
    pub content: String,
}

/// A document's original, for download.
#[derive(Clone, Debug)]
pub struct StoredFile {
    pub name: String,
    pub file_type: String,
}

/// The upload rules.
///
/// # Errors
/// Database errors.
pub async fn rules(conn: &mut PgConnection) -> Result<KnowledgeRules, TenancyError> {
    let value: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM platform_settings WHERE key = 'knowledge'")
            .fetch_optional(conn)
            .await?;
    Ok(value
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_else(|| KnowledgeRules {
            file_types: vec![],
            max_file_mb: 0,
            storage_mb_per_org: 0,
        }))
}

/// Checks the module and that the caller may at least look. Workspaces out
/// of reach are `NotFound`.
async fn check_access(
    conn: &mut PgConnection,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
) -> Result<Access, TenancyError> {
    let access = require_member(conn, tenant_id, actor).await?;
    if !access.can_in(Permission::KnowledgeRead, workspace_id) {
        return Err(TenancyError::NotFound);
    }
    let here: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM workspaces WHERE tenant_id = $1 AND id = $2)",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .fetch_one(&mut *conn)
    .await?;
    if !here {
        return Err(TenancyError::NotFound);
    }
    require_module(conn, tenant_id, keys::KNOWLEDGE).await?;
    Ok(access)
}

/// Storage the organization uses: knowledge documents and uploaded artifact
/// files (one allowance for both).
pub(crate) async fn used_bytes(
    conn: &mut PgConnection,
    tenant_id: Uuid,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT (COALESCE((SELECT sum(size_bytes) FROM knowledge_documents WHERE tenant_id = $1), 0)
               + COALESCE((SELECT sum(size_bytes) FROM artifact_versions
                            WHERE tenant_id = $1 AND storage_key IS NOT NULL), 0))::bigint",
    )
    .bind(tenant_id)
    .fetch_one(conn)
    .await
}

/// A workspace's documents, newest first.
///
/// # Errors
/// `NotFound`, `ModuleNotEnabled`; database errors.
pub async fn list(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
) -> Result<DocumentList, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = check_access(&mut tx, actor, tenant_id, workspace_id).await?;
    let model = embedding_model(&mut tx).await?;
    let rows = sqlx::query(
        "SELECT d.id, d.name, d.file_type, d.size_bytes, d.passage_count,
                u.display_name AS uploaded_by_name, d.created_at,
                $3::uuid IS NOT NULL AND NOT EXISTS (
                    SELECT 1 FROM knowledge_passages p
                     WHERE p.tenant_id = d.tenant_id AND p.document_id = d.id
                       AND p.embedding_model_id IS DISTINCT FROM $3) AS meaning_ready
           FROM knowledge_documents d LEFT JOIN users u ON u.id = d.uploaded_by
          WHERE d.tenant_id = $1 AND d.workspace_id = $2
          ORDER BY d.created_at DESC, d.id DESC LIMIT 500",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(model)
    .fetch_all(&mut *tx)
    .await?;
    let used = used_bytes(&mut tx, tenant_id).await?;
    let rules = rules(&mut tx).await?;
    tx.commit().await?;
    let documents = rows
        .iter()
        .map(|r| {
            Ok(DocumentView {
                id: r.try_get("id")?,
                name: r.try_get("name")?,
                file_type: r.try_get("file_type")?,
                size_bytes: r.try_get("size_bytes")?,
                passage_count: r.try_get("passage_count")?,
                uploaded_by_name: r.try_get("uploaded_by_name")?,
                created_at: r.try_get("created_at")?,
                meaning_ready: r.try_get("meaning_ready")?,
            })
        })
        .collect::<Result<_, sqlx::Error>>()?;
    Ok(DocumentList {
        documents,
        can_manage: access.can_in(Permission::KnowledgeManage, workspace_id),
        used_bytes: used,
        rules,
        meaning_search: model.is_some(),
    })
}

/// A file name as shown: the last path part, without control characters,
/// trimmed, at most 200 characters (the extension kept).
pub(crate) fn clean_name(name: &str) -> Result<String, TenancyError> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let cleaned: String = base.chars().filter(|c| !c.is_control()).collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() || (cleaned.starts_with('.') && !cleaned[1..].contains('.')) {
        return Err(TenancyError::field("file", "required"));
    }
    if cleaned.chars().count() <= NAME_MAX {
        return Ok(cleaned.to_owned());
    }
    let (stem, ext) = cleaned.rsplit_once('.').unwrap_or((cleaned, ""));
    let keep = NAME_MAX - ext.chars().count() - 1;
    Ok(format!(
        "{}.{ext}",
        stem.chars().take(keep).collect::<String>()
    ))
}

/// The kind from a file name's extension, when it is one of `allowed`.
fn file_type_of(name: &str, allowed: &[String]) -> Option<String> {
    let (_, ext) = name.rsplit_once('.')?;
    let ext = ext.to_ascii_lowercase();
    allowed.contains(&ext).then_some(ext)
}

/// Checks an upload before its file is read.
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`; validation errors on `file`:
/// `required`, `type_not_allowed`, `too_large`, `storage_full`.
pub async fn check_upload(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    name: &str,
    size_bytes: i64,
) -> Result<UploadPlan, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = check_access(&mut tx, actor, tenant_id, workspace_id).await?;
    if !access.can_in(Permission::KnowledgeManage, workspace_id) {
        return Err(TenancyError::Forbidden);
    }
    let rules = rules(&mut tx).await?;
    let used = used_bytes(&mut tx, tenant_id).await?;
    tx.commit().await?;
    let name = clean_name(name)?;
    if size_bytes <= 0 {
        return Err(TenancyError::field("file", "required"));
    }
    let file_type = file_type_of(&name, &rules.file_types)
        .ok_or_else(|| TenancyError::field("file", "type_not_allowed"))?;
    if size_bytes > rules.max_file_mb.saturating_mul(1024 * 1024) {
        return Err(TenancyError::field("file", "too_large"));
    }
    if used.saturating_add(size_bytes) > rules.storage_mb_per_org.saturating_mul(1024 * 1024) {
        return Err(TenancyError::field("file", "storage_full"));
    }
    Ok(UploadPlan {
        document_id: Uuid::now_v7(),
        name,
        file_type,
    })
}

/// Stores a read document and its passages.
///
/// # Errors
/// Validation error `file`/`storage_full` when the allowance ran out
/// meanwhile; the same access errors as [`check_upload`]; database errors.
pub async fn store(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    plan: &UploadPlan,
    doc: &ReadDocument<'_>,
    meta: &RequestMeta,
) -> Result<DocumentView, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = check_access(&mut tx, actor, tenant_id, workspace_id).await?;
    if !access.can_in(Permission::KnowledgeManage, workspace_id) {
        return Err(TenancyError::Forbidden);
    }
    // One upload at a time per organization, so the allowance holds.
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('knowledge:' || $1::text, 0))")
        .bind(tenant_id)
        .execute(&mut *tx)
        .await?;
    let rules = rules(&mut tx).await?;
    let used = used_bytes(&mut tx, tenant_id).await?;
    if used.saturating_add(doc.size_bytes) > rules.storage_mb_per_org.saturating_mul(1024 * 1024) {
        return Err(TenancyError::field("file", "storage_full"));
    }
    let passage_count = i32::try_from(doc.passages.len()).unwrap_or(i32::MAX);
    let row = sqlx::query(
        "INSERT INTO knowledge_documents (id, tenant_id, workspace_id, name, file_type, size_bytes,
                                         object_key, char_count, passage_count, uploaded_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
         RETURNING created_at",
    )
    .bind(plan.document_id)
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(&plan.name)
    .bind(&plan.file_type)
    .bind(doc.size_bytes)
    .bind(doc.object_key)
    .bind(i32::try_from(doc.char_count).unwrap_or(i32::MAX))
    .bind(passage_count)
    .bind(actor)
    .fetch_one(&mut *tx)
    .await?;
    let positions: Vec<i32> = (0..passage_count).collect();
    let ids: Vec<Uuid> = doc.passages.iter().map(|_| Uuid::now_v7()).collect();
    sqlx::query(
        "INSERT INTO knowledge_passages (id, tenant_id, workspace_id, document_id, position, content)
         SELECT p.id, $1, $2, $3, p.position, p.content
           FROM unnest($4::uuid[], $5::int[], $6::text[]) AS p (id, position, content)",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(plan.document_id)
    .bind(&ids)
    .bind(&positions)
    .bind(doc.passages)
    .execute(&mut *tx)
    .await?;
    let name: Option<String> = sqlx::query_scalar("SELECT display_name FROM users WHERE id = $1")
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "knowledge.document_added",
            target_type: "knowledge_document",
            target_id: Some(plan.document_id.to_string()),
            metadata: json!({
                "name": plan.name, "file_type": plan.file_type, "size_bytes": doc.size_bytes,
                "passages": passage_count,
            }),
        },
        meta,
    )
    .await?;
    tx.commit().await?;
    Ok(DocumentView {
        id: plan.document_id,
        name: plan.name.clone(),
        file_type: plan.file_type.clone(),
        size_bytes: doc.size_bytes,
        passage_count,
        uploaded_by_name: name,
        created_at: row.try_get("created_at")?,
        meaning_ready: false,
    })
}

/// Removes a document and its passages. The caller deletes the original.
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`; database errors.
pub async fn remove(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    document_id: Uuid,
    meta: &RequestMeta,
) -> Result<(), TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = check_access(&mut tx, actor, tenant_id, workspace_id).await?;
    let name: String = sqlx::query_scalar(
        "SELECT name FROM knowledge_documents
          WHERE tenant_id = $1 AND workspace_id = $2 AND id = $3",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(document_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(TenancyError::NotFound)?;
    if !access.can_in(Permission::KnowledgeManage, workspace_id) {
        return Err(TenancyError::Forbidden);
    }
    sqlx::query("DELETE FROM knowledge_documents WHERE tenant_id = $1 AND id = $2")
        .bind(tenant_id)
        .bind(document_id)
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "knowledge.document_removed",
            target_type: "knowledge_document",
            target_id: Some(document_id.to_string()),
            metadata: json!({ "name": name }),
        },
        meta,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Where a document's original is, for download.
///
/// # Errors
/// `NotFound`, `ModuleNotEnabled`; database errors.
pub async fn file(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    document_id: Uuid,
) -> Result<StoredFile, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    check_access(&mut tx, actor, tenant_id, workspace_id).await?;
    let (name, file_type): (String, String) = sqlx::query_as(
        "SELECT name, file_type FROM knowledge_documents
          WHERE tenant_id = $1 AND workspace_id = $2 AND id = $3",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(document_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(TenancyError::NotFound)?;
    tx.commit().await?;
    Ok(StoredFile { name, file_type })
}

/// The passages of a workspace's documents that best match `question`, most
/// relevant first. Words match as written or as the start of a longer word
/// (`fee` finds `fees`, `স্কুল` finds `স্কুলের`), in any language; common
/// English words are ignored. Runs in the caller's tenant-scoped
/// transaction; the caller has already checked access.
///
/// # Errors
/// Database errors.
pub async fn search(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    workspace_id: Uuid,
    question: &str,
    limit: i64,
) -> Result<Vec<Passage>, TenancyError> {
    let rows = sqlx::query(
        "WITH words AS (
             SELECT lexeme FROM unnest(to_tsvector('simple', left($3, 4000)))
              WHERE length(lexeme) >= 2
                AND strpos(lexeme, E'\\\\') = 0
                AND to_tsvector('english', lexeme) <> ''::tsvector),
         q AS (SELECT to_tsquery('simple', string_agg(
                          quote_literal(lexeme)
                          || CASE WHEN char_length(lexeme) >= 3 THEN ':*' ELSE '' END, ' | ')) AS q
                 FROM words)
         SELECT p.id, p.document_id, d.name AS document_name, p.content
           FROM knowledge_passages p
           JOIN knowledge_documents d ON d.tenant_id = p.tenant_id AND d.id = p.document_id,
                q
          WHERE p.tenant_id = $1 AND p.workspace_id = $2 AND p.search @@ q.q
          ORDER BY ts_rank_cd(p.search, q.q, 1) DESC, p.document_id, p.position
          LIMIT $4",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(question)
    .bind(limit.clamp(1, 20))
    .fetch_all(conn)
    .await?;
    rows.iter()
        .map(|r| {
            Ok(Passage {
                id: r.try_get("id")?,
                document_id: r.try_get("document_id")?,
                document_name: r.try_get("document_name")?,
                content: r.try_get("content")?,
            })
        })
        .collect::<Result<_, sqlx::Error>>()
        .map_err(TenancyError::from)
}

/// The switched-on default embedding model, if any.
///
/// # Errors
/// Database errors.
pub async fn embedding_model(conn: &mut PgConnection) -> Result<Option<Uuid>, TenancyError> {
    Ok(sqlx::query_scalar(
        "SELECT m.id FROM ai_models m JOIN ai_providers p ON p.id = m.provider_id
          WHERE m.kind = 'embedding' AND m.is_default AND m.enabled AND p.enabled",
    )
    .fetch_optional(conn)
    .await?)
}

/// The passages closest in meaning to a question's vector (from
/// `model_id`), most similar first. Passages without a vector from that
/// model are not considered. Runs in the caller's tenant-scoped transaction.
///
/// # Errors
/// Database errors.
pub async fn search_by_meaning(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    workspace_id: Uuid,
    model_id: Uuid,
    vector: &[f32],
    limit: i64,
) -> Result<Vec<Passage>, TenancyError> {
    // Keep scanning the index until enough passages of this workspace are found.
    sqlx::query("SELECT set_config('hnsw.iterative_scan', 'strict_order', true)")
        .execute(&mut *conn)
        .await?;
    let rows = sqlx::query(
        "SELECT p.id, p.document_id, d.name AS document_name, p.content
           FROM knowledge_passages p
           JOIN knowledge_documents d ON d.tenant_id = p.tenant_id AND d.id = p.document_id
          WHERE p.tenant_id = $1 AND p.workspace_id = $2 AND p.embedding_model_id = $3
          ORDER BY p.embedding <=> $4::vector
          LIMIT $5",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(model_id)
    .bind(ai_vector_text(vector))
    .bind(limit.clamp(1, 20))
    .fetch_all(conn)
    .await?;
    rows.iter()
        .map(|r| {
            Ok(Passage {
                id: r.try_get("id")?,
                document_id: r.try_get("document_id")?,
                document_name: r.try_get("document_name")?,
                content: r.try_get("content")?,
            })
        })
        .collect::<Result<_, sqlx::Error>>()
        .map_err(TenancyError::from)
}

/// `[0.1,0.2,…]`, as pgvector reads it.
fn ai_vector_text(v: &[f32]) -> String {
    let parts: Vec<String> = v.iter().map(ToString::to_string).collect();
    format!("[{}]", parts.join(","))
}

/// Joins word matches and meaning matches into one list (reciprocal rank
/// fusion): a passage near the top of either list, or found by both, comes
/// first. Ties keep word matches first.
#[must_use]
pub fn combine(words: Vec<Passage>, meaning: Vec<Passage>, limit: usize) -> Vec<Passage> {
    const K: f64 = 60.0;
    let mut scored: Vec<(f64, usize, Passage)> = Vec::new();
    for (list, offset) in [(words, 0usize), (meaning, 1usize)] {
        for (rank, p) in list.into_iter().enumerate() {
            let score = 1.0 / (K + f64::from(u32::try_from(rank).unwrap_or(u32::MAX)) + 1.0);
            if let Some(found) = scored.iter_mut().find(|(_, _, q)| q.id == p.id) {
                found.0 += score;
            } else {
                scored.push((score, offset, p));
            }
        }
    }
    scored.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().take(limit).map(|(_, _, p)| p).collect()
}

/// A document that still needs vectors, from the worker's to-do list.
#[derive(Clone, Debug)]
pub struct PendingDocument {
    pub tenant_id: Uuid,
    pub workspace_id: Uuid,
    pub document_id: Uuid,
    pub uploaded_by: Option<Uuid>,
}

/// Documents (across organizations) with passages that have no vector from
/// `model_id`, oldest first.
///
/// # Errors
/// Database errors.
pub async fn pending_documents(
    pool: &PgPool,
    model_id: Uuid,
    limit: i32,
) -> Result<Vec<PendingDocument>, TenancyError> {
    let rows: Vec<(Uuid, Uuid, Uuid, Option<Uuid>)> =
        sqlx::query_as("SELECT * FROM knowledge_embedding_work($1, $2)")
            .bind(model_id)
            .bind(limit)
            .fetch_all(pool)
            .await?;
    Ok(rows
        .into_iter()
        .map(
            |(tenant_id, workspace_id, document_id, uploaded_by)| PendingDocument {
                tenant_id,
                workspace_id,
                document_id,
                uploaded_by,
            },
        )
        .collect())
}

fn worker_actor(doc: &PendingDocument) -> Uuid {
    doc.uploaded_by.unwrap_or_else(Uuid::nil)
}

/// The next passages of a document that need a vector from `model_id`, in
/// order: `None` when the organization has no credits left (they wait).
///
/// # Errors
/// Database errors.
pub async fn next_unembedded(
    pool: &PgPool,
    doc: &PendingDocument,
    model_id: Uuid,
    limit: i64,
) -> Result<Option<Vec<(Uuid, String)>>, TenancyError> {
    let mut tx = context::scoped(pool, worker_actor(doc), Some(doc.tenant_id)).await?;
    match crate::credits::require_credits(&mut tx, doc.tenant_id).await {
        Err(TenancyError::InsufficientCredits) => return Ok(None),
        other => other?,
    }
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id, content FROM knowledge_passages
          WHERE tenant_id = $1 AND document_id = $2 AND embedding_model_id IS DISTINCT FROM $3
          ORDER BY position LIMIT $4",
    )
    .bind(doc.tenant_id)
    .bind(doc.document_id)
    .bind(model_id)
    .bind(limit)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(rows))
}

/// One embeddings call for knowledge, to record and charge.
#[derive(Clone, Debug)]
pub struct EmbeddingCall<'a> {
    pub model_id: Uuid,
    pub tenant_id: Uuid,
    pub workspace_id: Uuid,
    pub user_id: Option<Uuid>,
    pub input_tokens: u32,
    pub latency_ms: u32,
    pub error: Option<&'a str>,
}

/// Records an embeddings call (purpose `knowledge`) and charges its cost to
/// the organization's credits.
///
/// # Errors
/// Database errors.
pub async fn record_embedding_usage(
    conn: &mut PgConnection,
    call: &EmbeddingCall<'_>,
) -> Result<(), TenancyError> {
    let usage_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO ai_usage (id, model_id, tenant_id, workspace_id, user_id, purpose,
                               input_tokens, output_tokens, cost_usd, latency_ms, status, error_code)
         SELECT $1, m.id, $3, $4, $5, 'knowledge', $6, 0,
                round($6::numeric * m.input_price / 1000000, 8),
                $7, CASE WHEN $8::text IS NULL THEN 'ok' ELSE 'error' END, $8
           FROM ai_models m WHERE m.id = $2",
    )
    .bind(usage_id)
    .bind(call.model_id)
    .bind(call.tenant_id)
    .bind(call.workspace_id)
    .bind(call.user_id)
    .bind(i32::try_from(call.input_tokens).unwrap_or(i32::MAX))
    .bind(i32::try_from(call.latency_ms).unwrap_or(i32::MAX))
    .bind(call.error)
    .execute(&mut *conn)
    .await?;
    crate::credits::charge_usage(
        conn,
        call.tenant_id,
        call.workspace_id,
        call.user_id,
        usage_id,
    )
    .await
}

/// Saves vectors for passages (from `model_id`) and charges the call.
/// Passages removed meanwhile are skipped.
///
/// # Errors
/// Database errors.
pub async fn save_vectors(
    pool: &PgPool,
    doc: &PendingDocument,
    vectors: &[(Uuid, Vec<f32>)],
    call: &EmbeddingCall<'_>,
) -> Result<(), TenancyError> {
    let mut tx = context::scoped(pool, worker_actor(doc), Some(doc.tenant_id)).await?;
    let ids: Vec<Uuid> = vectors.iter().map(|(id, _)| *id).collect();
    let texts: Vec<String> = vectors.iter().map(|(_, v)| ai_vector_text(v)).collect();
    sqlx::query(
        "UPDATE knowledge_passages p
            SET embedding = v.vec::vector, embedding_model_id = $2
           FROM unnest($3::uuid[], $4::text[]) AS v (id, vec)
          WHERE p.tenant_id = $1 AND p.id = v.id",
    )
    .bind(doc.tenant_id)
    .bind(call.model_id)
    .bind(&ids)
    .bind(&texts)
    .execute(&mut *tx)
    .await?;
    record_embedding_usage(&mut tx, call).await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_and_meaning_matches_are_combined() {
        let p = |n: u128| Passage {
            id: Uuid::from_u128(n),
            document_id: Uuid::nil(),
            document_name: String::new(),
            content: n.to_string(),
        };
        // 3 is found both ways, so it comes first; then the two tops.
        let out = combine(vec![p(1), p(3)], vec![p(2), p(3)], 3);
        let ids: Vec<String> = out.into_iter().map(|p| p.content).collect();
        assert_eq!(ids, ["3", "1", "2"]);
        assert_eq!(combine(vec![p(1), p(2)], vec![], 1).len(), 1);
        assert_eq!(ai_vector_text(&[1.0, -0.5]), "[1,-0.5]");
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(
            clean_name("C:\\Users\\a\\Policy.pdf").ok(),
            Some("Policy.pdf".to_owned())
        );
        assert_eq!(
            clean_name("../../etc/passwd.txt").ok(),
            Some("passwd.txt".to_owned())
        );
        assert_eq!(
            clean_name(" ফেরত\u{7}নীতি.docx ").ok(),
            Some("ফেরতনীতি.docx".to_owned())
        );
        assert!(clean_name("  ").is_err());
        assert!(clean_name(".env").is_err());
        let long = format!("{}.pdf", "a".repeat(300));
        let cleaned = clean_name(&long).ok().unwrap_or_default();
        assert_eq!(cleaned.chars().count(), NAME_MAX);
        assert!(cleaned.ends_with(".pdf"));
    }

    #[test]
    fn kinds_must_be_allowed() {
        let allowed = vec!["pdf".to_owned(), "md".to_owned()];
        assert_eq!(file_type_of("a.PDF", &allowed), Some("pdf".to_owned()));
        assert_eq!(file_type_of("a.docx", &allowed), None);
        assert_eq!(file_type_of("pdf", &allowed), None);
    }
}
