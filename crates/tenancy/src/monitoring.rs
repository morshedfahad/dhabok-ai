//! Monitoring for organizations (roadmap step 9, part A): totals, a list of
//! runs (chat replies and workflow runs) with their cost, each run's trace,
//! and alerts. Needs the `monitoring` module; reading needs
//! `monitoring.read` across the organization, changing alerts needs
//! `alert.manage`.
//!
//! Only metadata is shown (agent, status, tokens, credits, timing, tools),
//! never message text: chat stays private to its author.

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgPool, Postgres, Row as _, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::access::{Access, Permission};
use crate::audit::{self, Event};
use crate::context::{self, RequestMeta};
use crate::error::TenancyError;
use crate::modules::{keys, require_module};
use crate::tenants::require_member;

/// Alert kinds, with the threshold suggested before one is set.
pub const ALERT_KINDS: [(&str, &str); 3] = [
    ("failures_per_hour", "5"),
    ("credits_per_day", "1000"),
    ("low_balance", "100"),
];

/// Totals for the period.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct MonitoringTotals {
    /// Chat replies and workflow runs.
    pub runs: i64,
    pub failed_runs: i64,
    pub chat_replies: i64,
    pub workflow_runs: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    /// Decimal string.
    pub credits_used: String,
    pub tool_calls: i64,
    pub tool_errors: i64,
}

/// One day (UTC).
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct DayUsage {
    /// `YYYY-MM-DD`.
    pub day: String,
    pub runs: i64,
    pub failed_runs: i64,
    /// Decimal string.
    pub credits_used: String,
}

/// Model calls by one agent (in chat and in workflows).
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct AgentUsage {
    pub agent_id: Option<Uuid>,
    /// Empty when the agent was deleted.
    pub name: Option<String>,
    pub calls: i64,
    pub failed_calls: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    /// Decimal string.
    pub credits_used: String,
}

/// The organization's monitoring overview.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct MonitoringSummary {
    pub days: i32,
    pub totals: MonitoringTotals,
    pub daily: Vec<DayUsage>,
    pub agents: Vec<AgentUsage>,
    /// Decimal string.
    pub balance: String,
}

/// One run: a chat reply or a workflow run.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct RunSummary {
    /// `chat` or `workflow`.
    pub kind: String,
    pub id: Uuid,
    pub workspace_id: Option<Uuid>,
    /// The agent (chat) or workflow.
    pub subject_id: Option<Uuid>,
    /// Empty when it was deleted.
    pub subject_name: Option<String>,
    /// `succeeded`, `failed`, or for workflows also `queued`, `running`,
    /// `cancelled`.
    pub status: String,
    pub error_code: Option<String>,
    pub input_tokens: i64,
    pub output_tokens: i64,
    /// Decimal string.
    pub credits_used: String,
    /// How long it took, when finished.
    pub duration_ms: Option<i64>,
    pub tool_calls: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// A page of runs, newest first.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct RunList {
    pub items: Vec<RunSummary>,
    pub has_more: bool,
}

/// Filters for [`runs`].
#[derive(Clone, Debug, Default)]
pub struct RunFilter<'a> {
    /// `chat` or `workflow`; `None` for both.
    pub kind: Option<&'a str>,
    pub failed_only: bool,
    pub days: i32,
}

/// One model call in a run.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct TraceStep {
    pub position: i32,
    /// The agent's name.
    pub label: String,
    pub model_name: Option<String>,
    pub status: String,
    pub error_code: Option<String>,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub latency_ms: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// One tool call in a run.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct TraceToolCall {
    pub tool_key: String,
    pub status: String,
    pub error_code: Option<String>,
    pub http_status: Option<i32>,
    pub latency_ms: i64,
    pub response_bytes: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// A run with its steps and tool calls.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct RunTrace {
    pub run: RunSummary,
    pub steps: Vec<TraceStep>,
    pub tool_calls: Vec<TraceToolCall>,
}

/// One alert rule.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct AlertRuleView {
    /// `failures_per_hour`, `credits_per_day` or `low_balance`.
    pub kind: String,
    pub enabled: bool,
    /// Decimal string.
    pub threshold: String,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_fired_at: Option<OffsetDateTime>,
}

/// An alert that fired.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct AlertEventView {
    pub id: Uuid,
    pub kind: String,
    /// Decimal strings.
    pub value: String,
    pub threshold: String,
    /// How many owners were emailed.
    pub recipients: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// The organization's alerts.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct AlertsView {
    /// The caller may change the rules.
    pub can_manage: bool,
    pub rules: Vec<AlertRuleView>,
    /// The latest 50, newest first.
    pub events: Vec<AlertEventView>,
}

/// A rule change.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct AlertRuleInput {
    pub enabled: bool,
    /// Decimal string above zero, up to 4 decimals.
    pub threshold: String,
}

/// Opens a read for monitoring: member, module, `monitoring.read`.
async fn open(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<(Transaction<'static, Postgres>, Access), TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    require_module(&mut tx, tenant_id, keys::MONITORING).await?;
    if !access.can_tenant_wide(Permission::MonitoringRead) {
        return Err(TenancyError::Forbidden);
    }
    Ok((tx, access))
}

/// The period: 1 to 90 days (default 7).
#[must_use]
pub fn clamp_days(days: Option<i32>) -> i32 {
    days.unwrap_or(7).clamp(1, 90)
}

/// Totals, a daily series and usage by agent for the last `days` days.
///
/// # Errors
/// `NotFound` for non-members; `ModuleNotEnabled`; `Forbidden`; database
/// errors.
pub async fn summary(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    days: i32,
) -> Result<MonitoringSummary, TenancyError> {
    let (mut tx, _) = open(pool, actor, tenant_id).await?;
    let t = sqlx::query(
        "WITH since AS (SELECT now() - make_interval(days => $2) AS at)
         SELECT
           (SELECT count(*) FROM ai_usage u, since WHERE u.tenant_id = $1 AND u.purpose = 'agent'
               AND u.created_at > since.at) AS chat_replies,
           (SELECT count(*) FROM ai_usage u, since WHERE u.tenant_id = $1 AND u.purpose = 'agent'
               AND u.status = 'error' AND u.created_at > since.at) AS chat_failed,
           (SELECT count(*) FROM workflow_runs r, since WHERE r.tenant_id = $1
               AND r.created_at > since.at) AS workflow_runs,
           (SELECT count(*) FROM workflow_runs r, since WHERE r.tenant_id = $1
               AND r.status = 'failed' AND r.created_at > since.at) AS workflow_failed,
           (SELECT coalesce(sum(u.input_tokens), 0)::bigint FROM ai_usage u, since
             WHERE u.tenant_id = $1 AND u.created_at > since.at) AS input_tokens,
           (SELECT coalesce(sum(u.output_tokens), 0)::bigint FROM ai_usage u, since
             WHERE u.tenant_id = $1 AND u.created_at > since.at) AS output_tokens,
           (SELECT coalesce(-sum(e.amount), 0)::text FROM credit_entries e, since
             WHERE e.tenant_id = $1 AND e.kind = 'usage' AND e.created_at > since.at) AS credits_used,
           (SELECT count(*) FROM tool_calls c, since WHERE c.tenant_id = $1
               AND c.created_at > since.at) AS tool_calls,
           (SELECT count(*) FROM tool_calls c, since WHERE c.tenant_id = $1 AND c.status = 'error'
               AND c.created_at > since.at) AS tool_errors,
           (SELECT coalesce((SELECT balance FROM credit_accounts WHERE tenant_id = $1), 0)::text) AS balance",
    )
    .bind(tenant_id)
    .bind(days)
    .fetch_one(&mut *tx)
    .await?;
    let chat_replies: i64 = t.try_get("chat_replies")?;
    let workflow_runs: i64 = t.try_get("workflow_runs")?;
    let totals = MonitoringTotals {
        runs: chat_replies + workflow_runs,
        failed_runs: t.try_get::<i64, _>("chat_failed")?
            + t.try_get::<i64, _>("workflow_failed")?,
        chat_replies,
        workflow_runs,
        input_tokens: t.try_get("input_tokens")?,
        output_tokens: t.try_get("output_tokens")?,
        credits_used: t.try_get("credits_used")?,
        tool_calls: t.try_get("tool_calls")?,
        tool_errors: t.try_get("tool_errors")?,
    };
    let balance: String = t.try_get("balance")?;

    let daily = sqlx::query(
        "SELECT to_char(d.day, 'YYYY-MM-DD') AS day,
                (SELECT count(*) FROM ai_usage u WHERE u.tenant_id = $1 AND u.purpose = 'agent'
                    AND u.created_at >= d.day AND u.created_at < d.day + interval '1 day')
              + (SELECT count(*) FROM workflow_runs r WHERE r.tenant_id = $1
                    AND r.created_at >= d.day AND r.created_at < d.day + interval '1 day') AS runs,
                (SELECT count(*) FROM ai_usage u WHERE u.tenant_id = $1 AND u.purpose = 'agent'
                    AND u.status = 'error'
                    AND u.created_at >= d.day AND u.created_at < d.day + interval '1 day')
              + (SELECT count(*) FROM workflow_runs r WHERE r.tenant_id = $1 AND r.status = 'failed'
                    AND r.created_at >= d.day AND r.created_at < d.day + interval '1 day') AS failed_runs,
                (SELECT coalesce(-sum(e.amount), 0)::text FROM credit_entries e
                  WHERE e.tenant_id = $1 AND e.kind = 'usage'
                    AND e.created_at >= d.day AND e.created_at < d.day + interval '1 day') AS credits_used
           FROM generate_series(date_trunc('day', now() AT TIME ZONE 'UTC') - make_interval(days => $2 - 1),
                                date_trunc('day', now() AT TIME ZONE 'UTC'), interval '1 day') AS g(local_day),
                LATERAL (SELECT g.local_day AT TIME ZONE 'UTC' AS day) d
          ORDER BY d.day",
    )
    .bind(tenant_id)
    .bind(days)
    .fetch_all(&mut *tx)
    .await?
    .iter()
    .map(|r| {
        Ok(DayUsage {
            day: r.try_get("day")?,
            runs: r.try_get("runs")?,
            failed_runs: r.try_get("failed_runs")?,
            credits_used: r.try_get("credits_used")?,
        })
    })
    .collect::<Result<Vec<_>, sqlx::Error>>()?;

    let agents = sqlx::query(
        "SELECT u.agent_id, a.name, count(*) AS calls,
                count(*) FILTER (WHERE u.status = 'error') AS failed_calls,
                coalesce(sum(u.input_tokens), 0)::bigint AS input_tokens,
                coalesce(sum(u.output_tokens), 0)::bigint AS output_tokens,
                coalesce(-sum(e.amount), 0)::text AS credits_used
           FROM ai_usage u
           LEFT JOIN agents a ON a.id = u.agent_id
           LEFT JOIN credit_entries e ON e.usage_id = u.id AND e.tenant_id = u.tenant_id
          WHERE u.tenant_id = $1 AND u.agent_id IS NOT NULL
            AND u.created_at > now() - make_interval(days => $2)
          GROUP BY u.agent_id, a.name
          ORDER BY calls DESC, a.name
          LIMIT 20",
    )
    .bind(tenant_id)
    .bind(days)
    .fetch_all(&mut *tx)
    .await?
    .iter()
    .map(|r| {
        Ok(AgentUsage {
            agent_id: r.try_get("agent_id")?,
            name: r.try_get("name")?,
            calls: r.try_get("calls")?,
            failed_calls: r.try_get("failed_calls")?,
            input_tokens: r.try_get("input_tokens")?,
            output_tokens: r.try_get("output_tokens")?,
            credits_used: r.try_get("credits_used")?,
        })
    })
    .collect::<Result<Vec<_>, sqlx::Error>>()?;
    tx.commit().await?;
    Ok(MonitoringSummary {
        days,
        totals,
        daily,
        agents,
        balance,
    })
}

/// Both kinds of run as one list (`$1` tenant, `$2` days).
const RUNS_SQL: &str = "
  SELECT 'chat' AS kind, u.id, u.workspace_id, u.agent_id AS subject_id, a.name AS subject_name,
         CASE u.status WHEN 'ok' THEN 'succeeded' ELSE 'failed' END AS status, u.error_code,
         u.input_tokens::bigint AS input_tokens, u.output_tokens::bigint AS output_tokens,
         coalesce((SELECT -sum(e.amount) FROM credit_entries e
                    WHERE e.tenant_id = u.tenant_id AND e.usage_id = u.id), 0)::text AS credits_used,
         u.latency_ms::bigint AS duration_ms,
         CASE WHEN u.source_id IS NULL THEN 0 ELSE
           (SELECT count(*) FROM tool_calls c WHERE c.tenant_id = u.tenant_id AND c.source = 'chat'
               AND c.source_id = u.source_id) END AS tool_calls,
         u.created_at
    FROM ai_usage u LEFT JOIN agents a ON a.id = u.agent_id
   WHERE u.tenant_id = $1 AND u.purpose = 'agent' AND u.created_at > now() - make_interval(days => $2)
  UNION ALL
  SELECT 'workflow', r.id, r.workspace_id, r.workflow_id, w.name, r.status, r.error_code,
         coalesce(s.input_tokens, 0), coalesce(s.output_tokens, 0),
         coalesce((SELECT -sum(e.amount) FROM ai_usage u
                     JOIN credit_entries e ON e.usage_id = u.id AND e.tenant_id = u.tenant_id
                    WHERE u.tenant_id = r.tenant_id AND u.source_id = r.id), 0)::text,
         CASE WHEN r.finished_at IS NOT NULL AND r.started_at IS NOT NULL
              THEN (extract(epoch FROM r.finished_at - r.started_at) * 1000)::bigint END,
         (SELECT count(*) FROM tool_calls c WHERE c.tenant_id = r.tenant_id AND c.source = 'workflow'
             AND c.source_id = r.id),
         r.created_at
    FROM workflow_runs r
    LEFT JOIN workflows w ON w.id = r.workflow_id
    LEFT JOIN LATERAL (SELECT sum(st.input_tokens)::bigint AS input_tokens,
                              sum(st.output_tokens)::bigint AS output_tokens
                         FROM workflow_run_steps st
                        WHERE st.tenant_id = r.tenant_id AND st.run_id = r.id) s ON true
   WHERE r.tenant_id = $1 AND r.created_at > now() - make_interval(days => $2)";

fn run_row(r: &sqlx::postgres::PgRow) -> Result<RunSummary, sqlx::Error> {
    Ok(RunSummary {
        kind: r.try_get("kind")?,
        id: r.try_get("id")?,
        workspace_id: r.try_get("workspace_id")?,
        subject_id: r.try_get("subject_id")?,
        subject_name: r.try_get("subject_name")?,
        status: r.try_get("status")?,
        error_code: r.try_get("error_code")?,
        input_tokens: r.try_get("input_tokens")?,
        output_tokens: r.try_get("output_tokens")?,
        credits_used: r.try_get("credits_used")?,
        duration_ms: r.try_get("duration_ms")?,
        tool_calls: r.try_get("tool_calls")?,
        created_at: r.try_get("created_at")?,
    })
}

/// Runs, newest first.
///
/// # Errors
/// As [`summary`].
pub async fn runs(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    filter: &RunFilter<'_>,
    (limit, offset): (i64, i64),
) -> Result<RunList, TenancyError> {
    let (mut tx, _) = open(pool, actor, tenant_id).await?;
    let sql = format!(
        "SELECT * FROM ({RUNS_SQL}) x
          WHERE ($3::text IS NULL OR x.kind = $3) AND (NOT $4 OR x.status = 'failed')
          ORDER BY x.created_at DESC, x.id DESC
          LIMIT $5 OFFSET $6"
    );
    let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(tenant_id)
        .bind(filter.days)
        .bind(filter.kind)
        .bind(filter.failed_only)
        .bind(limit + 1)
        .bind(offset)
        .fetch_all(&mut *tx)
        .await?;
    tx.commit().await?;
    let mut items = rows.iter().map(run_row).collect::<Result<Vec<_>, _>>()?;
    let has_more = items.len() > usize::try_from(limit).unwrap_or(usize::MAX);
    items.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
    Ok(RunList { items, has_more })
}

/// One run with its model calls and tool calls. `kind` is `chat` (the id
/// is the model call's) or `workflow` (the run's id).
///
/// # Errors
/// As [`summary`]; `NotFound`.
pub async fn trace(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    kind: &str,
    id: Uuid,
) -> Result<RunTrace, TenancyError> {
    if kind != "chat" && kind != "workflow" {
        return Err(TenancyError::NotFound);
    }
    let (mut tx, _) = open(pool, actor, tenant_id).await?;
    let sql = format!("SELECT * FROM ({RUNS_SQL}) x WHERE x.kind = $3 AND x.id = $4");
    let row = sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(tenant_id)
        .bind(3650_i32)
        .bind(kind)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(TenancyError::NotFound)?;
    let run = run_row(&row)?;
    let step = |r: &sqlx::postgres::PgRow| -> Result<TraceStep, sqlx::Error> {
        Ok(TraceStep {
            position: r.try_get("position")?,
            label: r.try_get("label")?,
            model_name: r.try_get("model_name")?,
            status: r.try_get("status")?,
            error_code: r.try_get("error_code")?,
            input_tokens: r.try_get("input_tokens")?,
            output_tokens: r.try_get("output_tokens")?,
            latency_ms: r.try_get("latency_ms")?,
            created_at: r.try_get("created_at")?,
        })
    };
    let (steps, source, source_id): (Vec<TraceStep>, &str, Option<Uuid>) = if kind == "chat" {
        let r = sqlx::query(
            "SELECT 1 AS position, coalesce(a.name, '') AS label, m.name AS model_name,
                    CASE u.status WHEN 'ok' THEN 'succeeded' ELSE 'failed' END AS status,
                    u.error_code, u.input_tokens::bigint AS input_tokens,
                    u.output_tokens::bigint AS output_tokens, u.latency_ms::bigint AS latency_ms,
                    u.created_at, u.source_id
               FROM ai_usage u
               LEFT JOIN agents a ON a.id = u.agent_id
               LEFT JOIN ai_models m ON m.id = u.model_id
              WHERE u.tenant_id = $1 AND u.id = $2",
        )
        .bind(tenant_id)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        (vec![step(&r)?], "chat", r.try_get("source_id")?)
    } else {
        let rows = sqlx::query(
            "SELECT s.position, s.agent_name AS label, m.name AS model_name, s.status, s.error_code,
                    s.input_tokens::bigint AS input_tokens, s.output_tokens::bigint AS output_tokens,
                    s.latency_ms::bigint AS latency_ms, s.created_at
               FROM workflow_run_steps s LEFT JOIN ai_models m ON m.id = s.model_id
              WHERE s.tenant_id = $1 AND s.run_id = $2
              ORDER BY s.position, s.created_at",
        )
        .bind(tenant_id)
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
        (
            rows.iter().map(step).collect::<Result<_, _>>()?,
            "workflow",
            Some(id),
        )
    };
    let tool_calls = match source_id {
        None => Vec::new(),
        Some(source_id) => sqlx::query(
            "SELECT tool_key, status, error_code, http_status, latency_ms::bigint AS latency_ms,
                    response_bytes::bigint AS response_bytes, created_at
               FROM tool_calls
              WHERE tenant_id = $1 AND source = $2 AND source_id = $3
              ORDER BY created_at, id
              LIMIT 200",
        )
        .bind(tenant_id)
        .bind(source)
        .bind(source_id)
        .fetch_all(&mut *tx)
        .await?
        .iter()
        .map(|r| {
            Ok(TraceToolCall {
                tool_key: r.try_get("tool_key")?,
                status: r.try_get("status")?,
                error_code: r.try_get("error_code")?,
                http_status: r.try_get("http_status")?,
                latency_ms: r.try_get("latency_ms")?,
                response_bytes: r.try_get("response_bytes")?,
                created_at: r.try_get("created_at")?,
            })
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()?,
    };
    tx.commit().await?;
    Ok(RunTrace {
        run,
        steps,
        tool_calls,
    })
}

/// The alert rules (every kind, with suggested thresholds for unset ones)
/// and the latest alerts.
///
/// # Errors
/// As [`summary`].
pub async fn alerts(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<AlertsView, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id).await?;
    let saved: Vec<(String, bool, String, Option<OffsetDateTime>)> = sqlx::query_as(
        "SELECT kind, enabled, trim_scale(threshold)::text, last_fired_at
           FROM alert_rules WHERE tenant_id = $1",
    )
    .bind(tenant_id)
    .fetch_all(&mut *tx)
    .await?;
    let rules = ALERT_KINDS
        .iter()
        .map(|(kind, suggested)| {
            saved.iter().find(|r| r.0 == *kind).map_or_else(
                || AlertRuleView {
                    kind: (*kind).to_owned(),
                    enabled: false,
                    threshold: (*suggested).to_owned(),
                    last_fired_at: None,
                },
                |r| AlertRuleView {
                    kind: r.0.clone(),
                    enabled: r.1,
                    threshold: r.2.clone(),
                    last_fired_at: r.3,
                },
            )
        })
        .collect();
    let events = sqlx::query(
        "SELECT id, kind, trim_scale(value)::text AS value, trim_scale(threshold)::text AS threshold,
                recipients, created_at
           FROM alert_events WHERE tenant_id = $1
          ORDER BY created_at DESC LIMIT 50",
    )
    .bind(tenant_id)
    .fetch_all(&mut *tx)
    .await?
    .iter()
    .map(|r| {
        Ok(AlertEventView {
            id: r.try_get("id")?,
            kind: r.try_get("kind")?,
            value: r.try_get("value")?,
            threshold: r.try_get("threshold")?,
            recipients: r.try_get("recipients")?,
            created_at: r.try_get("created_at")?,
        })
    })
    .collect::<Result<Vec<_>, sqlx::Error>>()?;
    tx.commit().await?;
    Ok(AlertsView {
        can_manage: access.can_tenant_wide(Permission::AlertManage),
        rules,
        events,
    })
}

/// Checks a threshold: a plain decimal above zero, up to 4 decimals, at
/// most 1,000,000,000; whole numbers for failures.
///
/// # Errors
/// `Validation` on `threshold`.
pub fn check_threshold(kind: &str, raw: &str) -> Result<String, TenancyError> {
    let bad = || TenancyError::field("threshold", "invalid");
    let t = raw.trim();
    let (whole, frac) = t.split_once('.').unwrap_or((t, ""));
    if whole.is_empty()
        || whole.len() > 10
        || frac.len() > 4
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !frac.bytes().all(|b| b.is_ascii_digit())
        || (t.contains('.') && frac.is_empty())
        || (kind == "failures_per_hour" && !frac.is_empty())
    {
        return Err(bad());
    }
    let value: f64 = t.parse().map_err(|_| bad())?;
    if value <= 0.0 || value > 1_000_000_000.0 {
        return Err(bad());
    }
    Ok(t.to_owned())
}

/// Saves one alert rule. Needs `alert.manage`.
///
/// # Errors
/// As [`summary`]; `NotFound` for an unknown kind; `Validation`.
pub async fn update_rule(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    kind: &str,
    input: &AlertRuleInput,
    meta: &RequestMeta,
) -> Result<AlertRuleView, TenancyError> {
    if !ALERT_KINDS.iter().any(|(k, _)| *k == kind) {
        return Err(TenancyError::NotFound);
    }
    let threshold = check_threshold(kind, &input.threshold)?;
    let (mut tx, access) = open(pool, actor, tenant_id).await?;
    if !access.can_tenant_wide(Permission::AlertManage) {
        return Err(TenancyError::Forbidden);
    }
    let (enabled, threshold, last_fired_at): (bool, String, Option<OffsetDateTime>) =
        sqlx::query_as(
            "INSERT INTO alert_rules (tenant_id, kind, threshold, enabled, updated_by)
             VALUES ($1, $2, $3::numeric, $4, $5)
             ON CONFLICT (tenant_id, kind) DO UPDATE
                SET threshold = EXCLUDED.threshold, enabled = EXCLUDED.enabled,
                    updated_by = EXCLUDED.updated_by, updated_at = now()
             RETURNING enabled, trim_scale(threshold)::text, last_fired_at",
        )
        .bind(tenant_id)
        .bind(kind)
        .bind(&threshold)
        .bind(input.enabled)
        .bind(actor)
        .fetch_one(&mut *tx)
        .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: None,
            actor_user_id: Some(actor),
            action: "alert.rule.updated",
            target_type: "alert_rule",
            target_id: Some(kind.to_owned()),
            metadata: json!({ "enabled": enabled, "threshold": threshold }),
        },
        meta,
    )
    .await?;
    tx.commit().await?;
    Ok(AlertRuleView {
        kind: kind.to_owned(),
        enabled,
        threshold,
        last_fired_at,
    })
}

/// The worker's alert check, across organizations: records alerts that
/// fired and queues emails to their owners. Returns how many fired.
///
/// # Errors
/// Database errors.
pub async fn fire_alerts(pool: &PgPool, base_url: &str) -> Result<i32, TenancyError> {
    Ok(sqlx::query_scalar("SELECT fire_alerts($1)")
        .bind(base_url)
        .fetch_one(pool)
        .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thresholds_are_checked() {
        assert_eq!(
            check_threshold("credits_per_day", " 250.5 ")
                .ok()
                .as_deref(),
            Some("250.5")
        );
        assert!(check_threshold("failures_per_hour", "3").is_ok());
        for bad in [
            "0",
            "-1",
            "1.",
            ".5",
            "1.23456",
            "1e3",
            "abc",
            "",
            "2000000000",
            "3.5",
        ] {
            assert!(check_threshold("failures_per_hour", bad).is_err(), "{bad}");
        }
        assert!(check_threshold("low_balance", "0.0001").is_ok());
        assert!(check_threshold("low_balance", "0.0000").is_err());
        assert_eq!(clamp_days(None), 7);
        assert_eq!(clamp_days(Some(500)), 90);
    }
}
