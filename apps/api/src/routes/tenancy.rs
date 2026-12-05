//! Tenancy endpoints: tenants, workspaces, members, invitations, teams, audit.
//!
//! Every route needs a session; state-changing routes also need the CSRF
//! header and an allowed origin. Authorization is decided in the `tenancy`
//! crate from the caller's role bindings, never from the request body.

use std::time::Duration;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse as _, Response};
use platform_core::ErrorCode;
use serde::Deserialize;
use serde_json::json;
use tenancy::audit::EventView;
use tenancy::invitations::{InvitationView, NewInvitation};
use tenancy::members::MemberView;
use tenancy::teams::TeamView;
use tenancy::tenants::TenantView;
use tenancy::workspaces::WorkspaceView;
use tenancy::{TenancyError, invitations, members, teams, tenants, workspaces};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{ClientMeta, Limit, RequireSession, auth_state, enforce};
use crate::error::ApiError;
use crate::state::AppState;

const HOUR: Duration = Duration::from_secs(3600);

impl From<TenancyError> for ApiError {
    fn from(err: TenancyError) -> Self {
        match err {
            TenancyError::NotFound => Self::new(ErrorCode::NotFound),
            TenancyError::Forbidden => Self::new(ErrorCode::Forbidden),
            TenancyError::Validation(fields) => Self::new(ErrorCode::ValidationFailed).with_details(json!({
                "fields": fields.iter().map(|f| json!({ "field": f.field, "code": f.code })).collect::<Vec<_>>()
            })),
            TenancyError::Conflict(reason) => Self::new(ErrorCode::Conflict).with_details(json!({ "reason": reason })),
            TenancyError::InvalidInvitation => Self::new(ErrorCode::InvalidToken),
            TenancyError::ModuleNotEnabled(module) => Self::new(ErrorCode::ModuleNotEnabled)
                .with_details(json!({ "module": module })),
            TenancyError::InsufficientCredits => Self::new(ErrorCode::InsufficientCredits),
            TenancyError::Database(e) => Self::internal(&e),
        }
    }
}

fn created<T: serde::Serialize>(body: T) -> Response {
    (StatusCode::CREATED, Json(body)).into_response()
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateTenant {
    pub name: String,
    /// `en` or `bn-BD`. Defaults to `en`.
    #[serde(default)]
    pub default_locale: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateNamed {
    pub name: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateInvitation {
    pub email: String,
    /// A tenant role or bundle key, for example `member` or `workspace_admin`.
    pub role: String,
    /// Invite into one workspace. Omit for a tenant-wide invitation.
    #[serde(default)]
    pub workspace_id: Option<Uuid>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct AcceptInvitation {
    pub token: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct AddTeamMember {
    pub membership_id: Uuid,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct MembersQuery {
    /// Only members who can reach this workspace.
    pub workspace_id: Option<Uuid>,
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct AuditQuery {
    /// 1 to 200; default 50.
    pub limit: Option<i64>,
}

// ---------- tenants ----------

/// Tenants the signed-in user belongs to.
#[utoipa::path(get, path = "/api/v1/tenants", tag = "tenancy",
    responses((status = 200, body = [TenantView]), (status = 401, body = platform_core::ErrorEnvelope)))]
pub async fn list_tenants(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
) -> Result<Json<Vec<TenantView>>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(tenants::list_mine(&auth.pool, s.user.id).await?))
}

/// Create a tenant. The caller becomes its owner; a default workspace is created.
#[utoipa::path(post, path = "/api/v1/tenants", tag = "tenancy", request_body = CreateTenant,
    responses((status = 201, body = TenantView), (status = 422, body = platform_core::ErrorEnvelope), (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn create_tenant(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Json(body): Json<CreateTenant>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[Limit {
            key: format!("tenant-create:{}", s.user.id),
            max: 10,
            window: HOUR,
        }],
    )
    .await?;
    let locale = body.default_locale.unwrap_or_else(|| s.user.locale.clone());
    let tenant = tenants::create(
        &auth.pool,
        s.user.id,
        &body.name,
        &locale,
        &meta.request_meta(),
    )
    .await?;
    Ok(created(tenant))
}

/// One tenant the caller belongs to.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}", tag = "tenancy",
    params(("tenant_id" = Uuid, Path)),
    responses((status = 200, body = TenantView), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn get_tenant(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
) -> Result<Json<TenantView>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(tenants::get(&auth.pool, s.user.id, tenant_id).await?))
}

/// Newest audit events (needs `audit.read` tenant-wide).
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/audit-events", tag = "tenancy",
    params(("tenant_id" = Uuid, Path), AuditQuery),
    responses((status = 200, body = [EventView]), (status = 403, body = platform_core::ErrorEnvelope), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn audit_events(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
    Query(q): Query<AuditQuery>,
) -> Result<Json<Vec<EventView>>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        tenants::audit_log(&auth.pool, s.user.id, tenant_id, q.limit.unwrap_or(50)).await?,
    ))
}

/// The organization's bundles, and every module with whether it has it.
/// Any member may look.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/modules", tag = "tenancy",
    params(("tenant_id" = Uuid, Path)),
    responses((status = 200, body = tenancy::modules::TenantModules), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn tenant_modules(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
) -> Result<Json<tenancy::modules::TenantModules>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        tenancy::modules::list(&auth.pool, s.user.id, tenant_id).await?,
    ))
}

/// The organization's menu for the caller, from their permissions and the
/// organization's modules.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/navigation", tag = "tenancy",
    params(("tenant_id" = Uuid, Path)),
    responses((status = 200, body = [tenancy::modules::NavEntry]), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn tenant_navigation(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
) -> Result<Json<Vec<tenancy::modules::NavEntry>>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        tenancy::modules::navigation(&auth.pool, s.user.id, tenant_id).await?,
    ))
}

// ---------- workspaces ----------

/// Workspaces the caller can read.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces", tag = "tenancy",
    params(("tenant_id" = Uuid, Path)),
    responses((status = 200, body = [WorkspaceView]), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn list_workspaces(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
) -> Result<Json<Vec<WorkspaceView>>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        workspaces::list(&auth.pool, s.user.id, tenant_id).await?,
    ))
}

/// Create a workspace (needs `workspace.create` tenant-wide).
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces", tag = "tenancy",
    params(("tenant_id" = Uuid, Path)), request_body = CreateNamed,
    responses((status = 201, body = WorkspaceView), (status = 403, body = platform_core::ErrorEnvelope), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn create_workspace(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
    Json(body): Json<CreateNamed>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let ws = workspaces::create(
        &auth.pool,
        s.user.id,
        tenant_id,
        &body.name,
        &meta.request_meta(),
    )
    .await?;
    Ok(created(ws))
}

/// One workspace the caller can read.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}", tag = "tenancy",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path)),
    responses((status = 200, body = WorkspaceView), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn get_workspace(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<WorkspaceView>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        workspaces::get(&auth.pool, s.user.id, tenant_id, workspace_id).await?,
    ))
}

// ---------- members and invitations ----------

/// Members of the tenant, or of one workspace.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/members", tag = "tenancy",
    params(("tenant_id" = Uuid, Path), MembersQuery),
    responses((status = 200, body = [MemberView]), (status = 403, body = platform_core::ErrorEnvelope), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn list_members(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
    Query(q): Query<MembersQuery>,
) -> Result<Json<Vec<MemberView>>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        members::list(&auth.pool, s.user.id, tenant_id, q.workspace_id).await?,
    ))
}

/// Pending invitations (needs `member.invite` tenant-wide).
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/invitations", tag = "tenancy",
    params(("tenant_id" = Uuid, Path)),
    responses((status = 200, body = [InvitationView]), (status = 403, body = platform_core::ErrorEnvelope), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn list_invitations(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
) -> Result<Json<Vec<InvitationView>>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        invitations::list_pending(&auth.pool, s.user.id, tenant_id).await?,
    ))
}

/// Invite someone by email, tenant-wide or into one workspace.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/invitations", tag = "tenancy",
    params(("tenant_id" = Uuid, Path)), request_body = CreateInvitation,
    responses((status = 201, body = InvitationView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn create_invitation(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
    Json(body): Json<CreateInvitation>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[Limit {
            key: format!("invite:{}", s.user.id),
            max: 50,
            window: HOUR,
        }],
    )
    .await?;
    let invitation = invitations::create(
        &auth.pool,
        &s.user,
        tenant_id,
        NewInvitation {
            email: &body.email,
            role: &body.role,
            workspace_id: body.workspace_id,
        },
        &auth.accounts.config().app_base_url,
        &meta.request_meta(),
    )
    .await?;
    Ok(created(invitation))
}

/// Revoke a pending invitation.
#[utoipa::path(delete, path = "/api/v1/tenants/{tenant_id}/invitations/{invitation_id}", tag = "tenancy",
    params(("tenant_id" = Uuid, Path), ("invitation_id" = Uuid, Path)),
    responses((status = 204), (status = 403, body = platform_core::ErrorEnvelope), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn revoke_invitation(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, invitation_id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode, ApiError> {
    let auth = auth_state(&state)?;
    invitations::revoke(
        &auth.pool,
        s.user.id,
        tenant_id,
        invitation_id,
        &meta.request_meta(),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Accept an invitation with the token from the email. The signed-in user's
/// verified email must match the invitation.
#[utoipa::path(post, path = "/api/v1/invitations/accept", tag = "tenancy", request_body = AcceptInvitation,
    responses((status = 200, body = TenantView), (status = 400, description = "Invalid, used, expired or not for this account", body = platform_core::ErrorEnvelope)))]
pub async fn accept_invitation(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Json(body): Json<AcceptInvitation>,
) -> Result<Json<TenantView>, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[Limit {
            key: format!("invite-accept:{}", s.user.id),
            max: 20,
            window: HOUR,
        }],
    )
    .await?;
    Ok(Json(
        invitations::accept(&auth.pool, &s.user, &body.token, &meta.request_meta()).await?,
    ))
}

// ---------- teams ----------

/// Teams in a workspace.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/teams", tag = "tenancy",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path)),
    responses((status = 200, body = [TeamView]), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn list_teams(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
) -> Result<Json<Vec<TeamView>>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        teams::list(&auth.pool, s.user.id, tenant_id, workspace_id).await?,
    ))
}

/// Create a team (needs `team.manage` in the workspace).
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/teams", tag = "tenancy",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path)), request_body = CreateNamed,
    responses((status = 201, body = TeamView), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope)))]
pub async fn create_team(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
    Json(body): Json<CreateNamed>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let team = teams::create(
        &auth.pool,
        s.user.id,
        tenant_id,
        workspace_id,
        &body.name,
        &meta.request_meta(),
    )
    .await?;
    Ok(created(team))
}

/// Add a member to a team.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/workspaces/{workspace_id}/teams/{team_id}/members", tag = "tenancy",
    params(("tenant_id" = Uuid, Path), ("workspace_id" = Uuid, Path), ("team_id" = Uuid, Path)), request_body = AddTeamMember,
    responses((status = 204), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn add_team_member(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path((tenant_id, workspace_id, team_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(body): Json<AddTeamMember>,
) -> Result<StatusCode, ApiError> {
    let auth = auth_state(&state)?;
    teams::add_member(
        &auth.pool,
        s.user.id,
        tenant_id,
        workspace_id,
        team_id,
        body.membership_id,
        &meta.request_meta(),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- role catalogue ----------

/// Roles that can be given to members, from the database (not hardcoded).
#[utoipa::path(get, path = "/api/v1/roles", tag = "tenancy",
    responses(
        (status = 200, body = [tenancy::catalog::AssignableRole]),
        (status = 401, body = platform_core::ErrorEnvelope)))]
pub async fn list_roles(
    State(state): State<AppState>,
    RequireSession(_current): RequireSession,
) -> Result<Json<Vec<tenancy::catalog::AssignableRole>>, ApiError> {
    let auth = auth_state(&state)?;
    tenancy::catalog::assignable_roles(&auth.pool)
        .await
        .map(Json)
        .map_err(|e| ApiError::internal(&e))
}
