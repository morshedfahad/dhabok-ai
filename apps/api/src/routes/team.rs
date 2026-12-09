//! Team controls: pause, resume, stop or replace a team member, its monthly
//! limit, and comments on a goal's steps. Authorization, module checks and
//! auditing happen in `tenancy::team`.

use axum::Json;
use axum::extract::{Path, State};
use tenancy::agents::AgentView;
use tenancy::team::{self, CommentInput, LimitInput, MemberAction, ReplaceInput, TaskComments};
use uuid::Uuid;

use crate::auth::{ClientMeta, Limit, RequireSession, auth_state, enforce};
use crate::error::ApiError;
use crate::state::AppState;

const HOUR: std::time::Duration = std::time::Duration::from_secs(3600);

/// Set or remove a team member's monthly credit limit (needs `agent.manage`).
/// Raising it lets steps waiting on the limit go on.
#[utoipa::path(put, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/agents/{agent_id}/limit", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("agent_id" = Uuid, Path)), request_body = LimitInput,
    responses((status = 200, body = AgentView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn set_limit(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, agent_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(body): Json<LimitInput>,
) -> Result<Json<AgentView>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        team::set_limit(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            agent_id,
            &body,
            &meta.request_meta(),
        )
        .await?,
    ))
}

/// Pause, resume or stop a team member (needs `agent.manage`). Pausing lets
/// a running step finish its current round; stopping cancels its open steps.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/agents/{agent_id}/{action}", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("agent_id" = Uuid, Path),
           ("action" = MemberAction, Path, description = "`pause`, `resume` or `stop`")),
    responses((status = 200, body = AgentView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope)))]
pub async fn control(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, agent_id, action)): Path<(Uuid, Uuid, Uuid, MemberAction)>,
) -> Result<Json<AgentView>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        team::control(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            agent_id,
            action,
            &meta.request_meta(),
        )
        .await?,
    ))
}

/// Give a team member's open steps to another member; the first is paused
/// if it was active (needs `agent.manage`).
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/agents/{agent_id}/replace", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("agent_id" = Uuid, Path)), request_body = ReplaceInput,
    responses((status = 200, body = AgentView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn replace(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, agent_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(body): Json<ReplaceInput>,
) -> Result<Json<AgentView>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        team::replace(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            agent_id,
            &body,
            &meta.request_meta(),
        )
        .await?,
    ))
}

/// A step's comments, oldest first (needs `objective.read`).
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/objectives/{objective_id}/tasks/{task_id}/comments", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("objective_id" = Uuid, Path), ("task_id" = Uuid, Path)),
    responses((status = 200, body = TaskComments), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn comments(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, objective_id, task_id)): Path<(Uuid, Uuid, Uuid, Uuid)>,
) -> Result<Json<TaskComments>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        team::comments(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            objective_id,
            task_id,
        )
        .await?,
    ))
}

/// Comment on a step; its member reads recent comments before it next works
/// on the step (the goal's starter, or someone who manages goals).
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/objectives/{objective_id}/tasks/{task_id}/comments", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("objective_id" = Uuid, Path), ("task_id" = Uuid, Path)),
    request_body = CommentInput,
    responses((status = 200, body = TaskComments), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope),
              (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn add_comment(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, objective_id, task_id)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    Json(body): Json<CommentInput>,
) -> Result<Json<TaskComments>, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[Limit {
            key: format!("task-comment:{}", s.user.id),
            max: 120,
            window: HOUR,
        }],
    )
    .await?;
    Ok(Json(
        team::add_comment(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            objective_id,
            task_id,
            &body,
            &meta.request_meta(),
        )
        .await?,
    ))
}

/// Give one step not yet started (or waiting) to another team member.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/objectives/{objective_id}/tasks/{task_id}/reassign", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("objective_id" = Uuid, Path), ("task_id" = Uuid, Path)),
    request_body = ReplaceInput,
    responses((status = 200, body = TaskComments), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn reassign(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, objective_id, task_id)): Path<(Uuid, Uuid, Uuid, Uuid)>,
    Json(body): Json<ReplaceInput>,
) -> Result<Json<TaskComments>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        team::reassign(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            objective_id,
            task_id,
            &body,
            &meta.request_meta(),
        )
        .await?,
    ))
}
