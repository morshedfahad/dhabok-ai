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

async fn used_bytes(conn: &mut PgConnection, tenant_id: Uuid) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT COALESCE(sum(size_bytes), 0)::bigint FROM knowledge_documents WHERE tenant_id = $1",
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
    let rows = sqlx::query(
        "SELECT d.id, d.name, d.file_type, d.size_bytes, d.passage_count,
                u.display_name AS uploaded_by_name, d.created_at
           FROM knowledge_documents d LEFT JOIN users u ON u.id = d.uploaded_by
          WHERE d.tenant_id = $1 AND d.workspace_id = $2
          ORDER BY d.created_at DESC, d.id DESC LIMIT 500",
    )
    .bind(tenant_id)
    .bind(workspace_id)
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
            })
        })
        .collect::<Result<_, sqlx::Error>>()?;
    Ok(DocumentList {
        documents,
        can_manage: access.can_in(Permission::KnowledgeManage, workspace_id),
        used_bytes: used,
        rules,
    })
}

/// A file name as shown: the last path part, without control characters,
/// trimmed, at most 200 characters (the extension kept).
fn clean_name(name: &str) -> Result<String, TenancyError> {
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
         SELECT p.document_id, d.name AS document_name, p.content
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
                document_id: r.try_get("document_id")?,
                document_name: r.try_get("document_name")?,
                content: r.try_get("content")?,
            })
        })
        .collect::<Result<_, sqlx::Error>>()
        .map_err(TenancyError::from)
}

#[cfg(test)]
mod tests {
    use super::*;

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
