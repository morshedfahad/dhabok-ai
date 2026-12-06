//! Workflows in a workspace (roadmap step 7, part A). Authorization, the
//! `workflows` module check, limits and auditing happen in
//! `tenancy::workflows`; the worker runs the steps.

use std::time::Duration;

use admin::workflow_templates::{WorkflowTemplateInput, WorkflowTemplateView};
use admin::workflows::WorkflowSettings;
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse as _, Response};
use serde::Deserialize;
use tenancy::workflow_schedules::{self, ScheduleInput, ScheduleList, ScheduleView};
use tenancy::workflows::{
    self, RunDetail, RunView, WorkflowInput, WorkflowList, WorkflowTemplateChoice, WorkflowUpdate,
    WorkflowView,
};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::{ClientMeta, Limit, RequireSession, auth_state, enforce};
use crate::error::ApiError;
use crate::routes::admin::{DENIED, Staff, db_error, request_meta};
use crate::state::AppState;

const HOUR: Duration = Duration::from_secs(3600);

/// What a run starts with.
#[derive(Debug, Deserialize, ToSchema)]
pub struct StartRun {
    /// Up to 20,000 characters; may be empty.
    #[serde(default)]
    pub input: String,
}

/// A workspace's workflows and the limits (needs `workflow.read`).
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/workflows", tag = "workflows",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path)),
    responses((status = 200, body = WorkflowList), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn list_workflows(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<WorkflowList>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        workflows::list(&auth.pool, s.user.id, tenant_id, workspace_id).await?,
    ))
}

/// Create a workflow (needs `workflow.manage`). Steps: `steps` errors
/// `required`, `too_many`, `instruction_required`, `agent_missing`, `invalid`.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/workflows", tag = "workflows",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path)), request_body = WorkflowInput,
    responses((status = 201, body = WorkflowView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope), (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn create_workflow(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<WorkflowInput>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[Limit {
            key: format!("workflow-create:{}", s.user.id),
            max: 60,
            window: HOUR,
        }],
    )
    .await?;
    let view = workflows::create(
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

/// One workflow with its current steps.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/workflows/{workflow_id}", tag = "workflows",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("workflow_id" = Uuid, Path)),
    responses((status = 200, body = WorkflowView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn get_workflow(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, workflow_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<Json<WorkflowView>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        workflows::get(&auth.pool, s.user.id, tenant_id, workspace_id, workflow_id).await?,
    ))
}

/// Save changes (needs `workflow.manage`). Different steps add a version;
/// runs keep the version they started with.
#[utoipa::path(put, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/workflows/{workflow_id}", tag = "workflows",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("workflow_id" = Uuid, Path)), request_body = WorkflowUpdate,
    responses((status = 200, body = WorkflowView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn update_workflow(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, workflow_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(body): Json<WorkflowUpdate>,
) -> Result<Json<WorkflowView>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        workflows::update(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            workflow_id,
            &body,
            &meta.request_meta(),
        )
        .await?,
    ))
}

/// Start a run (needs `workflow.run` and credits). `409` with
/// `too_many_active_runs` or `daily_run_limit` at the organization's limits.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/workflows/{workflow_id}/runs", tag = "workflows",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("workflow_id" = Uuid, Path)), request_body = StartRun,
    responses((status = 201, body = RunView), (status = 402, body = platform_core::ErrorEnvelope),
              (status = 403, body = platform_core::ErrorEnvelope), (status = 404, body = platform_core::ErrorEnvelope),
              (status = 409, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope),
              (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn start_run(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, workflow_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(body): Json<StartRun>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[Limit {
            key: format!("workflow-run:{}", s.user.id),
            max: 120,
            window: HOUR,
        }],
    )
    .await?;
    let run = workflows::start_run(
        &auth.pool,
        s.user.id,
        tenant_id,
        workspace_id,
        workflow_id,
        &body.input,
        &meta.request_meta(),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(run)).into_response())
}

/// A workflow's runs, newest first (the last 50).
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/workflows/{workflow_id}/runs", tag = "workflows",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("workflow_id" = Uuid, Path)),
    responses((status = 200, body = [RunView]), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn list_runs(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, workflow_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<Json<Vec<RunView>>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        workflows::runs(&auth.pool, s.user.id, tenant_id, workspace_id, workflow_id).await?,
    ))
}

/// One run with its finished steps.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/workflow-runs/{run_id}", tag = "workflows",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("run_id" = Uuid, Path)),
    responses((status = 200, body = RunDetail), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn get_run(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, run_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<Json<RunDetail>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        workflows::run(&auth.pool, s.user.id, tenant_id, workspace_id, run_id).await?,
    ))
}

/// Cancel a run that hasn't finished (whoever started it, or those who
/// manage workflows).
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/workflow-runs/{run_id}/cancel", tag = "workflows",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("run_id" = Uuid, Path)),
    responses((status = 204, description = "Cancelled"), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope)))]
pub async fn cancel_run(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, run_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    let auth = auth_state(&state)?;
    workflows::cancel_run(
        &auth.pool,
        s.user.id,
        tenant_id,
        workspace_id,
        run_id,
        &meta.request_meta(),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Workflow limits. Needs `admin.settings.read`.
#[utoipa::path(get, path = "/api/v1/admin/workflows/settings", tag = "workflows",
    responses((status = 200, body = WorkflowSettings), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn get_settings(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<WorkflowSettings>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    Ok(Json(
        admin::workflows::settings(&mut conn, &staff.access).await?,
    ))
}

/// Change the workflow limits. Needs `admin.settings.manage`.
#[utoipa::path(put, path = "/api/v1/admin/workflows/settings", tag = "workflows", request_body = WorkflowSettings,
    responses((status = 200, body = WorkflowSettings), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn update_settings(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Json(body): Json<WorkflowSettings>,
) -> Result<Json<WorkflowSettings>, ApiError> {
    let mut tx = auth_state(&state)?
        .admin_pool
        .begin()
        .await
        .map_err(db_error)?;
    let saved =
        admin::workflows::update_settings(&mut tx, &staff.access, &body, &request_meta(&meta))
            .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(saved))
}

/// Published workflow templates, with this workspace's agent suggested for
/// each step where one was made from the step's agent template.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/workflow-templates", tag = "workflows",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path)),
    responses((status = 200, body = [WorkflowTemplateChoice]), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn list_templates(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<Vec<WorkflowTemplateChoice>>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        workflows::templates(&auth.pool, s.user.id, tenant_id, workspace_id).await?,
    ))
}

/// A workflow's schedules.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/workflows/{workflow_id}/schedules", tag = "workflows",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("workflow_id" = Uuid, Path)),
    responses((status = 200, body = ScheduleList), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn list_schedules(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, workflow_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<Json<ScheduleList>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        workflow_schedules::list(&auth.pool, s.user.id, tenant_id, workspace_id, workflow_id)
            .await?,
    ))
}

/// Add a schedule (needs `workflow.manage` and `workflow.run`); it runs
/// as you. `409 schedule_limit` at the organization's limit.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/workflows/{workflow_id}/schedules", tag = "workflows",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("workflow_id" = Uuid, Path)), request_body = ScheduleInput,
    responses((status = 201, body = ScheduleView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope), (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn create_schedule(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, workflow_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(body): Json<ScheduleInput>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[Limit {
            key: format!("workflow-schedule:{}", s.user.id),
            max: 60,
            window: HOUR,
        }],
    )
    .await?;
    let view = workflow_schedules::create(
        &auth.pool,
        s.user.id,
        tenant_id,
        workspace_id,
        workflow_id,
        &body,
        &meta.request_meta(),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(view)).into_response())
}

/// Change a schedule; from now on it runs as you.
#[utoipa::path(put, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/workflow-schedules/{schedule_id}", tag = "workflows",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("schedule_id" = Uuid, Path)), request_body = ScheduleInput,
    responses((status = 200, body = ScheduleView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn update_schedule(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, schedule_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(body): Json<ScheduleInput>,
) -> Result<Json<ScheduleView>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        workflow_schedules::update(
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

/// Remove a schedule. Runs it started stay.
#[utoipa::path(delete, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/workflow-schedules/{schedule_id}", tag = "workflows",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("schedule_id" = Uuid, Path)),
    responses((status = 204, description = "Removed"), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn remove_schedule(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, schedule_id)): Path<(Uuid, Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    let auth = auth_state(&state)?;
    workflow_schedules::remove(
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

// ---------- workflow templates (staff) ----------

/// Every workflow template, drafts included. Needs `admin.ai.read`.
#[utoipa::path(get, path = "/api/v1/admin/workflows/templates", tag = "workflows",
    responses((status = 200, body = [WorkflowTemplateView]), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn admin_list_templates(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<Vec<WorkflowTemplateView>>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    Ok(Json(
        admin::workflow_templates::list(&mut conn, &staff.access).await?,
    ))
}

/// Add a workflow template. Needs `admin.ai.manage`.
#[utoipa::path(post, path = "/api/v1/admin/workflows/templates", tag = "workflows", request_body = WorkflowTemplateInput,
    responses((status = 201, body = WorkflowTemplateView), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn admin_create_template(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Json(body): Json<WorkflowTemplateInput>,
) -> Result<Response, ApiError> {
    let mut tx = auth_state(&state)?
        .admin_pool
        .begin()
        .await
        .map_err(db_error)?;
    let id = admin::workflow_templates::create(&mut tx, &staff.access, &body, &request_meta(&meta))
        .await?;
    let view = admin::workflow_templates::get(&mut tx, &staff.access, id).await?;
    tx.commit().await.map_err(db_error)?;
    Ok((StatusCode::CREATED, Json(view)).into_response())
}

/// Change a workflow template. Workflows already made from it keep their
/// copy. Needs `admin.ai.manage`.
#[utoipa::path(put, path = "/api/v1/admin/workflows/templates/{template_id}", tag = "workflows",
    request_body = WorkflowTemplateInput, params(("template_id" = Uuid, Path)),
    responses((status = 204, description = "Saved"), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn admin_update_template(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path(id): Path<Uuid>,
    Json(body): Json<WorkflowTemplateInput>,
) -> Result<StatusCode, ApiError> {
    let mut tx = auth_state(&state)?
        .admin_pool
        .begin()
        .await
        .map_err(db_error)?;
    admin::workflow_templates::update(&mut tx, &staff.access, id, &body, &request_meta(&meta))
        .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}
