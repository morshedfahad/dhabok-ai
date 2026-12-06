//! What tools an answer used (roadmap step 8, part A). Every call is kept
//! in `tool_calls` for the organization; a chat reply or a workflow step
//! keeps a short list of the tools it used, to show with it.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::modules::Localized;

/// A tool an answer used, as shown with it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ToolUsed {
    pub key: String,
    #[schema(value_type = Object)]
    pub name: Localized,
    /// `ok` or `error`.
    pub status: String,
}

/// One call, to keep.
#[derive(Clone, Debug)]
pub struct ToolCallRecord {
    pub tool_id: Option<Uuid>,
    pub tool_key: String,
    pub arguments: Value,
    /// `None` when it worked.
    pub error: Option<String>,
    pub http_status: Option<u16>,
    pub latency_ms: u32,
    pub response_bytes: u32,
}

/// Where calls happened.
#[derive(Clone, Copy, Debug)]
pub struct CallSource {
    pub tenant_id: Uuid,
    pub workspace_id: Uuid,
    pub agent_id: Option<Uuid>,
    /// `chat` or `workflow`.
    pub source: &'static str,
    /// The reply or the run.
    pub source_id: Option<Uuid>,
    pub user_id: Option<Uuid>,
}

/// Keeps calls, in the caller's organization-scoped transaction.
///
/// # Errors
/// Database errors.
pub async fn record(
    conn: &mut PgConnection,
    at: &CallSource,
    calls: &[ToolCallRecord],
) -> Result<(), sqlx::Error> {
    for c in calls {
        sqlx::query(
            "INSERT INTO tool_calls (id, tenant_id, workspace_id, tool_id, tool_key, agent_id, source,
                                     source_id, arguments, status, error_code, http_status,
                                     latency_ms, response_bytes, user_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
        )
        .bind(Uuid::now_v7())
        .bind(at.tenant_id)
        .bind(at.workspace_id)
        .bind(c.tool_id)
        .bind(&c.tool_key)
        .bind(at.agent_id)
        .bind(at.source)
        .bind(at.source_id)
        .bind(&c.arguments)
        .bind(if c.error.is_none() { "ok" } else { "error" })
        .bind(c.error.as_deref())
        .bind(c.http_status.map(i32::from))
        .bind(i32::try_from(c.latency_ms).unwrap_or(i32::MAX))
        .bind(i32::try_from(c.response_bytes).unwrap_or(i32::MAX))
        .bind(at.user_id)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// The tools list kept with an answer (`None` when none were used).
#[must_use]
pub fn stored(used: &[ToolUsed]) -> Option<sqlx::types::Json<&[ToolUsed]>> {
    (!used.is_empty()).then_some(sqlx::types::Json(used))
}

/// Reads a kept tools list.
#[must_use]
pub fn read(value: Option<sqlx::types::Json<Vec<ToolUsed>>>) -> Vec<ToolUsed> {
    value.map(|j| j.0).unwrap_or_default()
}
