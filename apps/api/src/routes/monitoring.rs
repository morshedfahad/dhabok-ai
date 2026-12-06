//! Monitoring for organizations (roadmap step 9, part A): overview, runs,
//! each run's trace, and alerts. Needs the monitoring module and
//! `monitoring.read`; changing alerts needs `alert.manage`.

use axum::Json;
use axum::extract::{Path, Query, State};
use serde::Deserialize;
use tenancy::monitoring::{
    self, AlertRuleInput, AlertRuleView, AlertsView, MonitoringSummary, RunFilter, RunList,
    RunTrace,
};
use utoipa::IntoParams;
use uuid::Uuid;

use crate::auth::{ClientMeta, RequireSession, auth_state};
use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PeriodQuery {
    /// 1 to 90 (default 7).
    pub days: Option<i32>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RunsQuery {
    /// 1 to 90 (default 7).
    pub days: Option<i32>,
    /// `chat` or `workflow`; both when absent.
    pub kind: Option<String>,
    /// Only failed runs.
    pub failed: Option<bool>,
    /// 1 to 100 (default 50).
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

/// Totals, a daily series and usage by agent.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/monitoring/summary", tag = "monitoring",
    params(("tenant_id" = Uuid, Path), PeriodQuery),
    responses((status = 200, body = MonitoringSummary), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn summary(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
    Query(q): Query<PeriodQuery>,
) -> Result<Json<MonitoringSummary>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        monitoring::summary(
            &auth.pool,
            s.user.id,
            tenant_id,
            monitoring::clamp_days(q.days),
        )
        .await?,
    ))
}

/// Chat replies and workflow runs, newest first.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/monitoring/runs", tag = "monitoring",
    params(("tenant_id" = Uuid, Path), RunsQuery),
    responses((status = 200, body = RunList), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn runs(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
    Query(q): Query<RunsQuery>,
) -> Result<Json<RunList>, ApiError> {
    let auth = auth_state(&state)?;
    let kind = q
        .kind
        .as_deref()
        .filter(|k| *k == "chat" || *k == "workflow");
    let filter = RunFilter {
        kind,
        failed_only: q.failed.unwrap_or(false),
        days: monitoring::clamp_days(q.days),
    };
    let page = admin::paging(q.limit, q.offset);
    Ok(Json(
        monitoring::runs(&auth.pool, s.user.id, tenant_id, &filter, page).await?,
    ))
}

/// One run with its model calls and tool calls. `kind` is `chat` or
/// `workflow`.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/monitoring/runs/{kind}/{run_id}", tag = "monitoring",
    params(("tenant_id" = Uuid, Path), ("kind" = String, Path), ("run_id" = Uuid, Path)),
    responses((status = 200, body = RunTrace), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn trace(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, kind, run_id)): Path<(Uuid, String, Uuid)>,
) -> Result<Json<RunTrace>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        monitoring::trace(&auth.pool, s.user.id, tenant_id, &kind, run_id).await?,
    ))
}

/// The alert rules and the latest alerts.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/monitoring/alerts", tag = "monitoring",
    params(("tenant_id" = Uuid, Path)),
    responses((status = 200, body = AlertsView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn alerts(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
) -> Result<Json<AlertsView>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        monitoring::alerts(&auth.pool, s.user.id, tenant_id).await?,
    ))
}

/// Change one alert rule (`failures_per_hour`, `credits_per_day` or
/// `low_balance`). Needs `alert.manage`.
#[utoipa::path(put, path = "/api/v1/tenants/{tenant_id}/monitoring/alerts/{kind}", tag = "monitoring",
    params(("tenant_id" = Uuid, Path), ("kind" = String, Path)),
    request_body = AlertRuleInput,
    responses((status = 200, body = AlertRuleView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn update_alert(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, kind)): Path<(Uuid, String)>,
    Json(input): Json<AlertRuleInput>,
) -> Result<Json<AlertRuleView>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        monitoring::update_rule(
            &auth.pool,
            s.user.id,
            tenant_id,
            &kind,
            &input,
            &meta.request_meta(),
        )
        .await?,
    ))
}
