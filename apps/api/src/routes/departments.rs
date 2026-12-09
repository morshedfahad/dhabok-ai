//! Departments (workforce Phase 7): organizations' teams of agents, and the
//! templates staff publish for them. Checks and auditing happen in
//! `tenancy::departments` and `admin::department_templates`.

use admin::department_templates::{DepartmentTemplateInput, DepartmentTemplateView};
use admin::workforce::{WorkforceRuntime, WorkforceSettings};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse as _, Response};
use tenancy::departments::{
    self, DepartmentInput, DepartmentList, DepartmentTemplateChoice, DepartmentView, MembersInput,
    NewDepartment,
};
use uuid::Uuid;

use crate::auth::{ClientMeta, RequireSession, auth_state};
use crate::error::ApiError;
use crate::routes::admin::{DENIED, Staff, db_error, request_meta};
use crate::state::AppState;

/// Department templates an organization may start from.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/department-templates", tag = "workforce",
    params(("tenant_id" = Uuid, Path)),
    responses((status = 200, body = [DepartmentTemplateChoice]), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn templates(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
) -> Result<Json<Vec<DepartmentTemplateChoice>>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        departments::templates(&auth.pool, s.user.id, tenant_id).await?,
    ))
}

/// A workspace's departments with their members (needs `department.read`).
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/departments", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path)),
    responses((status = 200, body = DepartmentList), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn list(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<DepartmentList>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        departments::list(&auth.pool, s.user.id, tenant_id, workspace_id).await?,
    ))
}

/// Add a department, blank or from a template; optionally set up the
/// template's team of agents (needs `department.manage`, and `agent.manage`
/// for the team).
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/departments", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path)), request_body = NewDepartment,
    responses((status = 201, body = DepartmentView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn create(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<NewDepartment>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let v = departments::create(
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

/// Change a department, or archive it (`status`).
#[utoipa::path(put, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/departments/{department_id}", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("department_id" = Uuid, Path)),
    request_body = DepartmentInput,
    responses((status = 200, body = DepartmentView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn update(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, department_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(body): Json<DepartmentInput>,
) -> Result<Json<DepartmentView>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        departments::update(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            department_id,
            &body,
            &meta.request_meta(),
        )
        .await?,
    ))
}

/// Replace a department's members: titles and who reports to whom.
#[utoipa::path(put, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/departments/{department_id}/members", tag = "workforce",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("department_id" = Uuid, Path)),
    request_body = MembersInput,
    responses((status = 200, body = DepartmentView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn set_members(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, department_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(body): Json<MembersInput>,
) -> Result<Json<DepartmentView>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        departments::set_members(
            &auth.pool,
            s.user.id,
            tenant_id,
            workspace_id,
            department_id,
            &body,
            &meta.request_meta(),
        )
        .await?,
    ))
}

/// Every department template. Needs `admin.ai.read`.
#[utoipa::path(get, path = "/api/v1/admin/department-templates", tag = "workforce",
    responses((status = 200, body = [DepartmentTemplateView]), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn admin_list(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<Vec<DepartmentTemplateView>>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    Ok(Json(
        admin::department_templates::list(&mut conn, &staff.access).await?,
    ))
}

/// Add a department template. Needs `admin.ai.manage`.
#[utoipa::path(post, path = "/api/v1/admin/department-templates", tag = "workforce", request_body = DepartmentTemplateInput,
    responses((status = 201, body = DepartmentTemplateView), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn admin_create(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Json(body): Json<DepartmentTemplateInput>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let mut tx = auth.admin_pool.begin().await.map_err(db_error)?;
    let id =
        admin::department_templates::create(&mut tx, &staff.access, &body, &request_meta(&meta))
            .await?;
    let view = admin::department_templates::get(&mut tx, &staff.access, id).await?;
    tx.commit().await.map_err(db_error)?;
    Ok((StatusCode::CREATED, Json(view)).into_response())
}

/// Change a department template (a new version), or archive it. Needs
/// `admin.ai.manage`.
#[utoipa::path(put, path = "/api/v1/admin/department-templates/{template_id}", tag = "workforce",
    request_body = DepartmentTemplateInput, params(("template_id" = Uuid, Path)),
    responses((status = 200, body = DepartmentTemplateView), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn admin_update(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path(id): Path<Uuid>,
    Json(body): Json<DepartmentTemplateInput>,
) -> Result<Json<DepartmentTemplateView>, ApiError> {
    let auth = auth_state(&state)?;
    let mut tx = auth.admin_pool.begin().await.map_err(db_error)?;
    admin::department_templates::update(&mut tx, &staff.access, id, &body, &request_meta(&meta))
        .await?;
    let view = admin::department_templates::get(&mut tx, &staff.access, id).await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(view))
}

/// The workforce limits. Needs `admin.settings.read`.
#[utoipa::path(get, path = "/api/v1/admin/workforce/settings", tag = "workforce",
    responses((status = 200, body = WorkforceSettings), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn admin_settings(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<WorkforceSettings>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    Ok(Json(
        admin::workforce::settings(&mut conn, &staff.access).await?,
    ))
}

/// Change the workforce limits. Needs `admin.settings.manage`.
#[utoipa::path(put, path = "/api/v1/admin/workforce/settings", tag = "workforce", request_body = WorkforceSettings,
    responses((status = 200, body = WorkforceSettings), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn admin_update_settings(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Json(body): Json<WorkforceSettings>,
) -> Result<Json<WorkforceSettings>, ApiError> {
    let auth = auth_state(&state)?;
    let mut tx = auth.admin_pool.begin().await.map_err(db_error)?;
    let saved =
        admin::workforce::update_settings(&mut tx, &staff.access, &body, &request_meta(&meta))
            .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(saved))
}

/// Workforce numbers across organizations (counts, durations, credits; no
/// content). Needs `admin.monitoring.read`.
#[utoipa::path(get, path = "/api/v1/admin/workforce/runtime", tag = "workforce",
    responses((status = 200, body = WorkforceRuntime), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn admin_runtime(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<WorkforceRuntime>, ApiError> {
    let mut conn = auth_state(&state)?
        .admin_pool
        .acquire()
        .await
        .map_err(db_error)?;
    Ok(Json(
        admin::workforce::runtime(&mut conn, &staff.access).await?,
    ))
}
