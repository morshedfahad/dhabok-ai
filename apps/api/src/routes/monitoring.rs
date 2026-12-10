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
use crate::routes::admin::{DENIED, Staff, db_error, request_meta};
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

// ---------- platform (Admin Portal) ----------

/// The platform overview: usage, cost, credits and revenue, by model, tool
/// and organization. Needs `admin.monitoring.read`.
#[utoipa::path(get, path = "/api/v1/admin/monitoring/summary", tag = "monitoring",
    params(PeriodQuery),
    responses((status = 200, body = admin::monitoring::PlatformSummary),
              (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn admin_summary(
    State(state): State<AppState>,
    staff: Staff,
    Query(q): Query<PeriodQuery>,
) -> Result<Json<admin::monitoring::PlatformSummary>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    Ok(Json(
        admin::monitoring::summary(
            &mut conn,
            &staff.access,
            admin::monitoring::clamp_days(q.days),
        )
        .await?,
    ))
}

/// The platform alert rules and the latest alerts. Needs
/// `admin.monitoring.read`.
#[utoipa::path(get, path = "/api/v1/admin/monitoring/alerts", tag = "monitoring",
    responses((status = 200, body = admin::monitoring::PlatformAlerts),
              (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn admin_alerts(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<admin::monitoring::PlatformAlerts>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    Ok(Json(
        admin::monitoring::alerts(&mut conn, &staff.access).await?,
    ))
}

/// Change one platform alert rule (`model_errors_per_hour`,
/// `tool_errors_per_hour` or `cost_per_day`). Needs
/// `admin.monitoring.manage`.
#[utoipa::path(put, path = "/api/v1/admin/monitoring/alerts/{kind}", tag = "monitoring",
    params(("kind" = String, Path)),
    request_body = admin::monitoring::PlatformAlertInput,
    responses((status = 200, body = admin::monitoring::PlatformAlertRule),
              (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn admin_update_alert(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path(kind): Path<String>,
    Json(input): Json<admin::monitoring::PlatformAlertInput>,
) -> Result<Json<admin::monitoring::PlatformAlertRule>, ApiError> {
    let mut tx = auth_state(&state)?
        .admin_pool
        .begin()
        .await
        .map_err(db_error)?;
    let saved =
        admin::monitoring::update_rule(&mut tx, &staff.access, &kind, &input, &request_meta(&meta))
            .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(saved))
}

/// How new accounts get on: sign-up to first result, and coming back.
/// Needs `admin.monitoring.read`.
#[utoipa::path(get, path = "/api/v1/admin/monitoring/growth", tag = "monitoring",
    params(PeriodQuery),
    responses((status = 200, body = admin::growth::GrowthFunnel),
              (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn admin_growth(
    State(state): State<AppState>,
    staff: Staff,
    Query(q): Query<PeriodQuery>,
) -> Result<Json<admin::growth::GrowthFunnel>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    Ok(Json(
        admin::growth::funnel(
            &mut conn,
            &staff.access,
            admin::monitoring::clamp_days(q.days),
        )
        .await?,
    ))
}
