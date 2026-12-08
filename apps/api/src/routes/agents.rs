//! Agents in a workspace (roadmap step 4, part B). Authorization, the
//! `agents` module check and auditing happen in `tenancy::agents`.

use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse as _, Response};
use tenancy::agents::{
    self, AgentInput, AgentList, AgentOptions, AgentUpdate, AgentVersionView, AgentView, MatchInput,
};
use uuid::Uuid;
use workforce::matching::AgentMatch;

use crate::auth::{ClientMeta, Limit, RequireSession, auth_state, enforce};
use crate::error::ApiError;
use crate::state::AppState;

const HOUR: Duration = Duration::from_secs(3600);

/// Models and published templates for the agent forms.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/agent-options", tag = "agents",
    params(("tenant_id" = Uuid, Path)),
    responses((status = 200, body = AgentOptions), (status = 403, description = "The organization doesn't have the agents module", body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn agent_options(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
) -> Result<Json<AgentOptions>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        agents::options(&auth.pool, s.user.id, tenant_id).await?,
    ))
}

/// A workspace's agents (needs `agent.read` there).
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/agents", tag = "agents",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path)),
    responses((status = 200, body = AgentList), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn list_agents(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<AgentList>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        agents::list(&auth.pool, s.user.id, tenant_id, workspace_id).await?,
    ))
}

/// The workspace's agents best suited to work needing some capabilities
/// (and a role like the one given), best first (needs `agent.read`).
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/agents/match", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path)), request_body = MatchInput,
    responses((status = 200, body = [AgentMatch]), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn match_agents(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<MatchInput>,
) -> Result<Json<Vec<AgentMatch>>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        agents::match_agents(&auth.pool, s.user.id, tenant_id, workspace_id, &body).await?,
    ))
}

/// Create an agent (needs `agent.manage`). Omit `model_id` for the default model.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/agents", tag = "agents",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path)), request_body = AgentInput,
    responses((status = 201, body = AgentView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope), (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn create_agent(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<AgentInput>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[Limit {
            key: format!("agent-create:{}", s.user.id),
            max: 60,
            window: HOUR,
        }],
    )
    .await?;
    let view = agents::create(
        &auth.pool,
        s.user.id,
        tenant_id,
        workspace_id,
        &body,
        &meta.request_meta(),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(view)).into_response())
}

/// One agent with its current setup.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/agents/{agent_id}", tag = "agents",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("agent_id" = Uuid, Path)),
    responses((status = 200, body = AgentView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn get_agent(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, agent_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<Json<AgentView>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        agents::get(&auth.pool, s.user.id, tenant_id, workspace_id, agent_id).await?,
    ))
}

/// Save changes (needs `agent.manage`). Changed instructions or model add a version.
#[utoipa::path(put, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/agents/{agent_id}", tag = "agents",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("agent_id" = Uuid, Path)), request_body = AgentUpdate,
    responses((status = 200, body = AgentView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn update_agent(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, agent_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(body): Json<AgentUpdate>,
) -> Result<Json<AgentView>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        agents::update(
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

/// Every version of an agent, newest first.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/agents/{agent_id}/versions", tag = "agents",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("agent_id" = Uuid, Path)),
    responses((status = 200, body = [AgentVersionView]), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn agent_versions(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, agent_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<Json<Vec<AgentVersionView>>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        agents::versions(&auth.pool, s.user.id, tenant_id, workspace_id, agent_id).await?,
    ))
}

/// Make an old version current again (added as a new version; needs `agent.manage`).
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/agents/{agent_id}/versions/{version}/restore", tag = "agents",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("agent_id" = Uuid, Path), ("version" = i32, Path)),
    responses((status = 200, body = AgentView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope)))]
pub async fn restore_version(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, agent_id, version)): Path<(Uuid, Uuid, Uuid, i32)>,
) -> Result<Json<AgentView>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        agents::restore(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            agent_id,
            version,
            &meta.request_meta(),
        )
        .await?,
    ))
}
