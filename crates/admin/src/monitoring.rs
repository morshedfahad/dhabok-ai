//! Platform monitoring (roadmap step 9, part B): usage across
//! organizations, AI cost against credits and revenue, error rates by model
//! and tool, and platform alerts. Reading needs `admin.monitoring.read`;
//! changing alerts needs `admin.monitoring.manage`.
//!
//! Only metadata is read: chat messages stay unreadable to staff.

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Row as _, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::RequestMeta;
use crate::access::{AdminPermission, PlatformAccess};
use crate::audit::{self, Actor};
use crate::error::AdminError;

/// Platform alert kinds, with the threshold suggested before one is set.
pub const PLATFORM_ALERT_KINDS: [(&str, &str); 3] = [
    ("model_errors_per_hour", "20"),
    ("tool_errors_per_hour", "50"),
    ("cost_per_day", "100"),
];

/// Totals for the period. Decimal amounts are strings.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct PlatformTotals {
    /// Chat replies and workflow runs.
    pub runs: i64,
    pub failed_runs: i64,
    /// Model calls by organizations (tests by staff not counted).
    pub model_calls: i64,
    pub model_errors: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    /// What the AI providers charge, in USD.
    pub cost_usd: String,
    /// Credits organizations used.
    pub credits_used: String,
    /// Credits bought through paid orders.
    pub credits_sold: String,
    /// Organizations with any model call.
    pub active_organizations: i64,
    pub tool_calls: i64,
    pub tool_errors: i64,
}

/// Paid orders in one currency.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct Revenue {
    pub currency: String,
    /// Decimal string.
    pub amount: String,
    pub orders: i64,
}

/// One day (UTC).
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct PlatformDay {
    /// `YYYY-MM-DD`.
    pub day: String,
    pub runs: i64,
    pub failed_runs: i64,
    /// Decimal strings.
    pub cost_usd: String,
    pub credits_used: String,
}

/// Calls to one model.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ModelHealth {
    pub model_id: Uuid,
    pub model_name: String,
    pub provider_name: String,
    pub calls: i64,
    pub errors: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    /// Decimal string, USD.
    pub cost_usd: String,
    pub avg_latency_ms: i64,
}

/// Calls to one tool.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ToolHealth {
    pub tool_key: String,
    pub calls: i64,
    pub errors: i64,
    pub avg_latency_ms: i64,
    /// The most frequent error code, if any.
    pub top_error: Option<String>,
}

/// One organization's use.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct OrganizationUsage {
    pub tenant_id: Uuid,
    pub name: String,
    pub model_calls: i64,
    pub model_errors: i64,
    /// Decimal strings.
    pub credits_used: String,
    pub cost_usd: String,
}

/// The platform overview.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct PlatformSummary {
    pub days: i32,
    pub totals: PlatformTotals,
    pub revenue: Vec<Revenue>,
    pub daily: Vec<PlatformDay>,
    pub models: Vec<ModelHealth>,
    pub tools: Vec<ToolHealth>,
    /// The 20 organizations with the highest AI cost.
    pub organizations: Vec<OrganizationUsage>,
}

/// One platform alert rule.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct PlatformAlertRule {
    /// `model_errors_per_hour`, `tool_errors_per_hour` or `cost_per_day`.
    pub kind: String,
    pub enabled: bool,
    /// Decimal string.
    pub threshold: String,
    #[serde(with = "time::serde::rfc3339::option")]
    #[schema(value_type = Option<String>, format = DateTime)]
    pub last_fired_at: Option<OffsetDateTime>,
}

/// A platform alert that fired.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct PlatformAlertEvent {
    pub id: Uuid,
    pub kind: String,
    /// Decimal strings.
    pub value: String,
    pub threshold: String,
    /// How many staff were emailed.
    pub recipients: i32,
    #[serde(with = "time::serde::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: OffsetDateTime,
}

/// The platform alerts.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct PlatformAlerts {
    pub can_manage: bool,
    pub rules: Vec<PlatformAlertRule>,
    /// The latest 50, newest first.
    pub events: Vec<PlatformAlertEvent>,
}

/// A rule change.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct PlatformAlertInput {
    pub enabled: bool,
    /// Decimal string above zero, up to 4 decimals; whole numbers for the
    /// per-hour kinds.
    pub threshold: String,
}

/// The period: 1 to 90 days (default 7).
#[must_use]
pub fn clamp_days(days: Option<i32>) -> i32 {
    days.unwrap_or(7).clamp(1, 90)
}

/// The platform overview for the last `days` days.
///
/// # Errors
/// `Forbidden`; database errors.
pub async fn summary(
    conn: &mut PgConnection,
    access: &PlatformAccess,
    days: i32,
) -> Result<PlatformSummary, AdminError> {
    access.require(AdminPermission::MonitoringRead)?;
    let t = sqlx::query(
        "WITH since AS (SELECT now() - make_interval(days => $1) AS at)
         SELECT
           (SELECT count(*) FROM ai_usage u, since WHERE u.purpose = 'agent' AND u.created_at > since.at)
         + (SELECT count(*) FROM workflow_runs r, since WHERE r.created_at > since.at) AS runs,
           (SELECT count(*) FROM ai_usage u, since WHERE u.purpose = 'agent' AND u.status = 'error'
               AND u.created_at > since.at)
         + (SELECT count(*) FROM workflow_runs r, since WHERE r.status = 'failed'
               AND r.created_at > since.at) AS failed_runs,
           (SELECT count(*) FROM ai_usage u, since WHERE u.purpose <> 'test' AND u.created_at > since.at) AS model_calls,
           (SELECT count(*) FROM ai_usage u, since WHERE u.purpose <> 'test' AND u.status = 'error'
               AND u.created_at > since.at) AS model_errors,
           (SELECT coalesce(sum(u.input_tokens), 0)::bigint FROM ai_usage u, since
             WHERE u.purpose <> 'test' AND u.created_at > since.at) AS input_tokens,
           (SELECT coalesce(sum(u.output_tokens), 0)::bigint FROM ai_usage u, since
             WHERE u.purpose <> 'test' AND u.created_at > since.at) AS output_tokens,
           (SELECT trim_scale(coalesce(sum(u.cost_usd), 0))::text FROM ai_usage u, since
             WHERE u.created_at > since.at) AS cost_usd,
           (SELECT trim_scale(coalesce(-sum(e.amount), 0))::text FROM credit_entries e, since
             WHERE e.kind = 'usage' AND e.created_at > since.at) AS credits_used,
           (SELECT trim_scale(coalesce(sum(o.credits), 0))::text FROM payment_orders o, since
             WHERE o.status = 'paid' AND o.paid_at > since.at) AS credits_sold,
           (SELECT count(DISTINCT u.tenant_id) FROM ai_usage u, since
             WHERE u.tenant_id IS NOT NULL AND u.created_at > since.at) AS active_organizations,
           (SELECT count(*) FROM tool_calls c, since WHERE c.created_at > since.at) AS tool_calls,
           (SELECT count(*) FROM tool_calls c, since WHERE c.status = 'error'
               AND c.created_at > since.at) AS tool_errors",
    )
    .bind(days)
    .fetch_one(&mut *conn)
    .await?;
    let totals = PlatformTotals {
        runs: t.try_get("runs")?,
        failed_runs: t.try_get("failed_runs")?,
        model_calls: t.try_get("model_calls")?,
        model_errors: t.try_get("model_errors")?,
        input_tokens: t.try_get("input_tokens")?,
        output_tokens: t.try_get("output_tokens")?,
        cost_usd: t.try_get("cost_usd")?,
        credits_used: t.try_get("credits_used")?,
        credits_sold: t.try_get("credits_sold")?,
        active_organizations: t.try_get("active_organizations")?,
        tool_calls: t.try_get("tool_calls")?,
        tool_errors: t.try_get("tool_errors")?,
    };

    let revenue = sqlx::query(
        "SELECT currency, trim_scale(sum(amount))::text AS amount, count(*) AS orders
           FROM payment_orders
          WHERE status = 'paid' AND paid_at > now() - make_interval(days => $1)
          GROUP BY currency ORDER BY currency",
    )
    .bind(days)
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(|r| {
        Ok(Revenue {
            currency: r.try_get("currency")?,
            amount: r.try_get("amount")?,
            orders: r.try_get("orders")?,
        })
    })
    .collect::<Result<Vec<_>, sqlx::Error>>()?;

    let daily = sqlx::query(
        "SELECT to_char(d.day, 'YYYY-MM-DD') AS day,
                (SELECT count(*) FROM ai_usage u WHERE u.purpose = 'agent'
                    AND u.created_at >= d.day AND u.created_at < d.day + interval '1 day')
              + (SELECT count(*) FROM workflow_runs r
                    WHERE r.created_at >= d.day AND r.created_at < d.day + interval '1 day') AS runs,
                (SELECT count(*) FROM ai_usage u WHERE u.purpose = 'agent' AND u.status = 'error'
                    AND u.created_at >= d.day AND u.created_at < d.day + interval '1 day')
              + (SELECT count(*) FROM workflow_runs r WHERE r.status = 'failed'
                    AND r.created_at >= d.day AND r.created_at < d.day + interval '1 day') AS failed_runs,
                (SELECT trim_scale(coalesce(sum(u.cost_usd), 0))::text FROM ai_usage u
                  WHERE u.created_at >= d.day AND u.created_at < d.day + interval '1 day') AS cost_usd,
                (SELECT trim_scale(coalesce(-sum(e.amount), 0))::text FROM credit_entries e
                  WHERE e.kind = 'usage'
                    AND e.created_at >= d.day AND e.created_at < d.day + interval '1 day') AS credits_used
           FROM generate_series(date_trunc('day', now() AT TIME ZONE 'UTC') - make_interval(days => $1 - 1),
                                date_trunc('day', now() AT TIME ZONE 'UTC'), interval '1 day') AS g(local_day),
                LATERAL (SELECT g.local_day AT TIME ZONE 'UTC' AS day) d
          ORDER BY d.day",
    )
    .bind(days)
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(|r| {
        Ok(PlatformDay {
            day: r.try_get("day")?,
            runs: r.try_get("runs")?,
            failed_runs: r.try_get("failed_runs")?,
            cost_usd: r.try_get("cost_usd")?,
            credits_used: r.try_get("credits_used")?,
        })
    })
    .collect::<Result<Vec<_>, sqlx::Error>>()?;

    let models = sqlx::query(
        "SELECT m.id, m.name AS model_name, p.name AS provider_name, count(*) AS calls,
                count(*) FILTER (WHERE u.status = 'error') AS errors,
                coalesce(sum(u.input_tokens), 0)::bigint AS input_tokens,
                coalesce(sum(u.output_tokens), 0)::bigint AS output_tokens,
                trim_scale(coalesce(sum(u.cost_usd), 0))::text AS cost_usd,
                coalesce(avg(u.latency_ms), 0)::bigint AS avg_latency_ms
           FROM ai_usage u
           JOIN ai_models m ON m.id = u.model_id
           JOIN ai_providers p ON p.id = m.provider_id
          WHERE u.purpose <> 'test' AND u.created_at > now() - make_interval(days => $1)
          GROUP BY m.id, m.name, p.name
          ORDER BY calls DESC, m.name
          LIMIT 50",
    )
    .bind(days)
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(|r| {
        Ok(ModelHealth {
            model_id: r.try_get("id")?,
            model_name: r.try_get("model_name")?,
            provider_name: r.try_get("provider_name")?,
            calls: r.try_get("calls")?,
            errors: r.try_get("errors")?,
            input_tokens: r.try_get("input_tokens")?,
            output_tokens: r.try_get("output_tokens")?,
            cost_usd: r.try_get("cost_usd")?,
            avg_latency_ms: r.try_get("avg_latency_ms")?,
        })
    })
    .collect::<Result<Vec<_>, sqlx::Error>>()?;

    let tools = sqlx::query(
        "SELECT c.tool_key, count(*) AS calls, count(*) FILTER (WHERE c.status = 'error') AS errors,
                coalesce(avg(c.latency_ms), 0)::bigint AS avg_latency_ms,
                (SELECT e.error_code FROM tool_calls e
                  WHERE e.tool_key = c.tool_key AND e.status = 'error'
                    AND e.created_at > now() - make_interval(days => $1)
                  GROUP BY e.error_code ORDER BY count(*) DESC, e.error_code LIMIT 1) AS top_error
           FROM tool_calls c
          WHERE c.created_at > now() - make_interval(days => $1)
          GROUP BY c.tool_key
          ORDER BY calls DESC, c.tool_key
          LIMIT 50",
    )
    .bind(days)
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(|r| {
        Ok(ToolHealth {
            tool_key: r.try_get("tool_key")?,
            calls: r.try_get("calls")?,
            errors: r.try_get("errors")?,
            avg_latency_ms: r.try_get("avg_latency_ms")?,
            top_error: r.try_get("top_error")?,
        })
    })
    .collect::<Result<Vec<_>, sqlx::Error>>()?;

    let organizations = sqlx::query(
        "SELECT t.id, t.name, count(*) AS model_calls,
                count(*) FILTER (WHERE u.status = 'error') AS model_errors,
                trim_scale(coalesce(sum(u.cost_usd), 0))::text AS cost_usd,
                (SELECT trim_scale(coalesce(-sum(e.amount), 0))::text FROM credit_entries e
                  WHERE e.tenant_id = t.id AND e.kind = 'usage'
                    AND e.created_at > now() - make_interval(days => $1)) AS credits_used
           FROM ai_usage u JOIN tenants t ON t.id = u.tenant_id
          WHERE u.created_at > now() - make_interval(days => $1)
          GROUP BY t.id, t.name
          ORDER BY sum(u.cost_usd) DESC, t.name
          LIMIT 20",
    )
    .bind(days)
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(|r| {
        Ok(OrganizationUsage {
            tenant_id: r.try_get("id")?,
            name: r.try_get("name")?,
            model_calls: r.try_get("model_calls")?,
            model_errors: r.try_get("model_errors")?,
            credits_used: r.try_get("credits_used")?,
            cost_usd: r.try_get("cost_usd")?,
        })
    })
    .collect::<Result<Vec<_>, sqlx::Error>>()?;

    Ok(PlatformSummary {
        days,
        totals,
        revenue,
        daily,
        models,
        tools,
        organizations,
    })
}

/// The platform alert rules (every kind, with suggested thresholds for
/// unset ones) and the latest alerts.
///
/// # Errors
/// `Forbidden`; database errors.
pub async fn alerts(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<PlatformAlerts, AdminError> {
    access.require(AdminPermission::MonitoringRead)?;
    let saved: Vec<(String, bool, String, Option<OffsetDateTime>)> = sqlx::query_as(
        "SELECT kind, enabled, trim_scale(threshold)::text, last_fired_at FROM platform_alert_rules",
    )
    .fetch_all(&mut *conn)
    .await?;
    let rules = PLATFORM_ALERT_KINDS
        .iter()
        .map(|(kind, suggested)| {
            saved.iter().find(|r| r.0 == *kind).map_or_else(
                || PlatformAlertRule {
                    kind: (*kind).to_owned(),
                    enabled: false,
                    threshold: (*suggested).to_owned(),
                    last_fired_at: None,
                },
                |r| PlatformAlertRule {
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
           FROM platform_alert_events ORDER BY created_at DESC LIMIT 50",
    )
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(|r| {
        Ok(PlatformAlertEvent {
            id: r.try_get("id")?,
            kind: r.try_get("kind")?,
            value: r.try_get("value")?,
            threshold: r.try_get("threshold")?,
            recipients: r.try_get("recipients")?,
            created_at: r.try_get("created_at")?,
        })
    })
    .collect::<Result<Vec<_>, sqlx::Error>>()?;
    Ok(PlatformAlerts {
        can_manage: access.has(AdminPermission::MonitoringManage),
        rules,
        events,
    })
}

/// Checks a threshold: a plain decimal above zero, up to 4 decimals, at
/// most 1,000,000,000; whole numbers for the per-hour kinds.
///
/// # Errors
/// `Validation` on `threshold`.
pub fn check_threshold(kind: &str, raw: &str) -> Result<String, AdminError> {
    let bad = || AdminError::Validation {
        field: "threshold",
        code: "invalid",
    };
    let t = raw.trim();
    let (whole, frac) = t.split_once('.').unwrap_or((t, ""));
    if whole.is_empty()
        || whole.len() > 10
        || frac.len() > 4
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !frac.bytes().all(|b| b.is_ascii_digit())
        || (t.contains('.') && frac.is_empty())
        || (kind.ends_with("_per_hour") && !frac.is_empty())
    {
        return Err(bad());
    }
    let value: f64 = t.parse().map_err(|_| bad())?;
    if value <= 0.0 || value > 1_000_000_000.0 {
        return Err(bad());
    }
    Ok(t.to_owned())
}

/// Saves one platform alert rule. Needs `admin.monitoring.manage`.
///
/// # Errors
/// `Forbidden`; `NotFound` for an unknown kind; `Validation`; database
/// errors.
pub async fn update_rule(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    kind: &str,
    input: &PlatformAlertInput,
    meta: &RequestMeta,
) -> Result<PlatformAlertRule, AdminError> {
    access.require(AdminPermission::MonitoringManage)?;
    if !PLATFORM_ALERT_KINDS.iter().any(|(k, _)| *k == kind) {
        return Err(AdminError::NotFound);
    }
    let threshold = check_threshold(kind, &input.threshold)?;
    let (enabled, threshold, last_fired_at): (bool, String, Option<OffsetDateTime>) =
        sqlx::query_as(
            "INSERT INTO platform_alert_rules (kind, threshold, enabled, updated_by)
             VALUES ($1, $2::numeric, $3, $4)
             ON CONFLICT (kind) DO UPDATE
                SET threshold = EXCLUDED.threshold, enabled = EXCLUDED.enabled,
                    updated_by = EXCLUDED.updated_by, updated_at = now()
             RETURNING enabled, trim_scale(threshold)::text, last_fired_at",
        )
        .bind(kind)
        .bind(&threshold)
        .bind(input.enabled)
        .bind(access.user_id)
        .fetch_one(&mut **tx)
        .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "monitoring.alert.updated",
        ("platform_alert", kind),
        json!({ "enabled": enabled, "threshold": threshold }),
        meta,
    )
    .await?;
    Ok(PlatformAlertRule {
        kind: kind.to_owned(),
        enabled,
        threshold,
        last_fired_at,
    })
}

/// The worker's platform alert check: records alerts that fired and queues
/// emails to staff. Runs on the app pool (the database function does the
/// cross-table work). Returns how many fired.
///
/// # Errors
/// Database errors.
pub async fn fire_alerts(pool: &sqlx::PgPool, admin_url: &str) -> Result<i32, sqlx::Error> {
    sqlx::query_scalar("SELECT fire_platform_alerts($1)")
        .bind(admin_url)
        .fetch_one(pool)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thresholds_are_checked() {
        assert_eq!(
            check_threshold("cost_per_day", " 12.5 ").ok().as_deref(),
            Some("12.5")
        );
        assert!(check_threshold("model_errors_per_hour", "20").is_ok());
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
            assert!(
                check_threshold("tool_errors_per_hour", bad).is_err(),
                "{bad}"
            );
        }
        assert_eq!(clamp_days(Some(0)), 1);
    }
}
