//! Usage records: tokens and provider cost for every call, append-only.
//! Cost is computed in the database with decimal arithmetic, from the
//! model's prices (US dollars per million tokens) at the time of the call.

use sqlx::PgConnection;
use uuid::Uuid;

use crate::TokenUsage;

/// What a call was for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// A connection test from the Admin Portal.
    Test,
    /// A reply from an agent (step 4C).
    Agent,
    /// Vectors for an organization's documents or questions (step 6B).
    Knowledge,
}

impl Purpose {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Test => "test",
            Self::Agent => "agent",
            Self::Knowledge => "knowledge",
        }
    }
}

/// One call to record.
#[derive(Clone, Debug)]
pub struct UsageRecord<'a> {
    pub model_id: Uuid,
    pub tenant_id: Option<Uuid>,
    pub workspace_id: Option<Uuid>,
    pub user_id: Option<Uuid>,
    pub purpose: Purpose,
    pub tokens: TokenUsage,
    pub latency_ms: u32,
    /// `None` when the call succeeded, otherwise the error code.
    pub error: Option<&'a str>,
}

/// Records a call and returns its provider cost in US dollars, as text
/// (exact decimal).
///
/// # Errors
/// Database errors.
pub async fn record(conn: &mut PgConnection, r: &UsageRecord<'_>) -> Result<String, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO ai_usage (id, model_id, tenant_id, workspace_id, user_id, purpose,
                               input_tokens, output_tokens, cost_usd, latency_ms, status, error_code)
         SELECT $1, m.id, $3, $4, $5, $6, $7, $8,
                round(($7::numeric * m.input_price + $8::numeric * m.output_price) / 1000000, 8),
                $9, CASE WHEN $10::text IS NULL THEN 'ok' ELSE 'error' END, $10
           FROM ai_models m WHERE m.id = $2
         RETURNING cost_usd::text",
    )
    .bind(Uuid::now_v7())
    .bind(r.model_id)
    .bind(r.tenant_id)
    .bind(r.workspace_id)
    .bind(r.user_id)
    .bind(r.purpose.as_str())
    .bind(i32::try_from(r.tokens.input_tokens).unwrap_or(i32::MAX))
    .bind(i32::try_from(r.tokens.output_tokens).unwrap_or(i32::MAX))
    .bind(i32::try_from(r.latency_ms).unwrap_or(i32::MAX))
    .bind(r.error)
    .fetch_one(conn)
    .await
}
