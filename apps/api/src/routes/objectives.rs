//! Objectives: goals given to the Master AI CEO (workforce Phase 4).
//! Authorization, the `workforce` module check, limits and auditing happen
//! in `tenancy::objectives`; the worker does the planning.

use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse as _, Response};
use tenancy::objective_schedules::{self, GoalScheduleInput, GoalScheduleList, GoalScheduleView};
use tenancy::objectives::{
    self, ApprovalInbox, BudgetInput, DecisionInput, ObjectiveDetail, ObjectiveInput,
    ObjectiveList, ReplanInput,
};
use uuid::Uuid;

use crate::auth::{ClientMeta, Limit, RequireSession, auth_state, enforce};
use crate::error::ApiError;
use crate::state::AppState;

const HOUR: Duration = Duration::from_secs(3600);

/// A workspace's objectives, newest first (needs `objective.read`).
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/objectives", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path)),
    responses((status = 200, body = ObjectiveList), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn list(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<ObjectiveList>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        objectives::list(&auth.pool, s.user.id, tenant_id, workspace_id).await?,
    ))
}

/// Give the Master AI CEO a goal (needs `objective.run` and credits). It is
/// planned in the background: the objective is `planning` until the plan is
/// ready (`awaiting_confirmation`) or planning failed.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/objectives", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path)), request_body = ObjectiveInput,
    responses((status = 201, body = ObjectiveDetail), (status = 402, body = platform_core::ErrorEnvelope),
              (status = 403, body = platform_core::ErrorEnvelope), (status = 404, body = platform_core::ErrorEnvelope),
              (status = 409, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope),
              (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn create(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<ObjectiveInput>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[Limit {
            key: format!("objective:{}", s.user.id),
            max: 30,
            window: HOUR,
        }],
    )
    .await?;
    let d = objectives::create(
        &auth.pool,
        s.user.id,
        tenant_id,
        workspace_id,
        &body,
        &meta.request_meta(),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(d)).into_response())
}

/// One objective with its plan and tasks (needs `objective.read`).
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/objectives/{objective_id}", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("objective_id" = Uuid, Path)),
    responses((status = 200, body = ObjectiveDetail), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn get(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, objective_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<Json<ObjectiveDetail>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        objectives::get(&auth.pool, s.user.id, tenant_id, workspace_id, objective_id).await?,
    ))
}

/// Accept the plan: the Agent Factory reuses existing agents where they
/// offer the needed capabilities, sets up new ones otherwise (needs
/// `agent.manage`), and the tasks are registered.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/objectives/{objective_id}/confirm", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("objective_id" = Uuid, Path)),
    responses((status = 200, body = ObjectiveDetail), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope)))]
pub async fn confirm(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, objective_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<Json<ObjectiveDetail>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        objectives::confirm(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            objective_id,
            &meta.request_meta(),
        )
        .await?,
    ))
}

/// Cancel an objective that hasn't finished, and its open tasks.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/objectives/{objective_id}/cancel", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("objective_id" = Uuid, Path)),
    responses((status = 200, body = ObjectiveDetail), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope)))]
pub async fn cancel(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, objective_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<Json<ObjectiveDetail>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        objectives::cancel(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            objective_id,
            &meta.request_meta(),
        )
        .await?,
    ))
}

/// Ask the Master AI CEO for a new plan (before confirming, or after
/// planning failed).
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/objectives/{objective_id}/replan", tag = "workforce",
    request_body(content = Option<ReplanInput>, description = "Optional: what to change."),
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("objective_id" = Uuid, Path)),
    responses((status = 200, body = ObjectiveDetail), (status = 402, body = platform_core::ErrorEnvelope),
              (status = 403, body = platform_core::ErrorEnvelope), (status = 404, body = platform_core::ErrorEnvelope),
              (status = 409, body = platform_core::ErrorEnvelope), (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn replan(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, objective_id)): Path<(Uuid, Uuid, Uuid)>,
    body: axum::body::Bytes,
) -> Result<Json<ObjectiveDetail>, ApiError> {
    // The body is optional: an empty one asks for a new plan without words.
    let input: ReplanInput = if body.iter().all(u8::is_ascii_whitespace) {
        ReplanInput::default()
    } else {
        serde_json::from_slice(&body)
            .map_err(|_| ApiError::new(platform_core::ErrorCode::BadRequest))?
    };
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[Limit {
            key: format!("objective:{}", s.user.id),
            max: 30,
            window: HOUR,
        }],
    )
    .await?;
    Ok(Json(
        objectives::replan(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            objective_id,
            &input,
            &meta.request_meta(),
        )
        .await?,
    ))
}

/// Set a larger budget: tasks paused because the budget was used up run on.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/objectives/{objective_id}/budget", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("objective_id" = Uuid, Path)),
    request_body = BudgetInput,
    responses((status = 200, body = ObjectiveDetail), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn raise_budget(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, objective_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(body): Json<BudgetInput>,
) -> Result<Json<ObjectiveDetail>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        objectives::raise_budget(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            objective_id,
            &body,
            &meta.request_meta(),
        )
        .await?,
    ))
}

/// Approve or decline a call an agent is waiting on; its task goes on.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/objectives/{objective_id}/approvals/{approval_id}", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("objective_id" = Uuid, Path),
           ("approval_id" = Uuid, Path)),
    request_body = DecisionInput,
    responses((status = 200, body = ObjectiveDetail), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope)))]
pub async fn decide(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, objective_id, approval_id)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    Json(body): Json<DecisionInput>,
) -> Result<Json<ObjectiveDetail>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        objectives::decide(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            objective_id,
            approval_id,
            &body,
            &meta.request_meta(),
        )
        .await?,
    ))
}

/// Give the same goal again (same autonomy and budget): a new objective,
/// planned afresh (needs `objective.run` and credits).
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/objectives/{objective_id}/again", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("objective_id" = Uuid, Path)),
    responses((status = 201, body = ObjectiveDetail), (status = 402, body = platform_core::ErrorEnvelope),
              (status = 403, body = platform_core::ErrorEnvelope), (status = 404, body = platform_core::ErrorEnvelope),
              (status = 409, body = platform_core::ErrorEnvelope), (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn again(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, objective_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[Limit {
            key: format!("objective:{}", s.user.id),
            max: 30,
            window: HOUR,
        }],
    )
    .await?;
    let d = objectives::again(
        &auth.pool,
        s.user.id,
        tenant_id,
        workspace_id,
        objective_id,
        &meta.request_meta(),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(d)).into_response())
}

/// A workspace's scheduled goals (needs `objective.read`).
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/objective-schedules", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path)),
    responses((status = 200, body = GoalScheduleList), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn list_schedules(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<GoalScheduleList>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        objective_schedules::list(&auth.pool, s.user.id, tenant_id, workspace_id).await?,
    ))
}

/// Schedule a goal: given to the Master AI CEO by itself every hour, day or
/// week, as the caller (needs `objective.run`).
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/objective-schedules", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path)), request_body = GoalScheduleInput,
    responses((status = 201, body = GoalScheduleView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn create_schedule(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<GoalScheduleInput>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let v = objective_schedules::create(
        &auth.pool,
        s.user.id,
        tenant_id,
        workspace_id,
        &body,
        &meta.request_meta(),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(v)).into_response())
}

/// Change a scheduled goal; from now on it starts as the caller.
#[utoipa::path(put, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/objective-schedules/{schedule_id}", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("schedule_id" = Uuid, Path)),
    request_body = GoalScheduleInput,
    responses((status = 200, body = GoalScheduleView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn update_schedule(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, schedule_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(body): Json<GoalScheduleInput>,
) -> Result<Json<GoalScheduleView>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        objective_schedules::update(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            schedule_id,
            &body,
            &meta.request_meta(),
        )
        .await?,
    ))
}

/// Remove a scheduled goal. Goals it started stay.
#[utoipa::path(delete, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/objective-schedules/{schedule_id}", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("schedule_id" = Uuid, Path)),
    responses((status = 204), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn remove_schedule(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, schedule_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    let auth = auth_state(&state)?;
    objective_schedules::remove(
        &auth.pool,
        s.user.id,
        tenant_id,
        workspace_id,
        schedule_id,
        &meta.request_meta(),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Calls waiting for approval across a workspace's goals, oldest first.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/approvals", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path)),
    responses((status = 200, body = ApprovalInbox), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn inbox(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<ApprovalInbox>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        objectives::inbox(&auth.pool, s.user.id, tenant_id, workspace_id).await?,
    ))
}
