//! The OpenAPI document, generated from the handlers.

use axum::Json;
use platform_core::{ErrorBody, ErrorCode, ErrorEnvelope};
use utoipa::OpenApi;

use crate::routes::{auth, health, tenancy};

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Dhabok AI API",
        description = "Dhabok AI platform API. Every error uses the `ErrorEnvelope` schema, and every response carries an `X-Request-Id` header."
    ),
    paths(
        health::health,
        health::ready,
        auth::sign_up,
        auth::verify_email,
        auth::resend_verification,
        auth::sign_in,
        auth::sign_out,
        auth::current_session,
        auth::forgot_password,
        auth::reset_password,
        tenancy::list_tenants,
        tenancy::create_tenant,
        tenancy::get_tenant,
        tenancy::audit_events,
        tenancy::list_workspaces,
        tenancy::create_workspace,
        tenancy::get_workspace,
        tenancy::list_members,
        tenancy::list_invitations,
        tenancy::create_invitation,
        tenancy::revoke_invitation,
        tenancy::accept_invitation,
        tenancy::list_teams,
        tenancy::create_team,
        tenancy::add_team_member
    ),
    components(schemas(ErrorEnvelope, ErrorBody, ErrorCode)),
    tags(
        (name = "system", description = "Health and readiness"),
        (name = "tenancy", description = "Tenants, workspaces, members, invitations, teams and the audit log. Resources outside the caller's reach answer 404."),
        (name = "auth", description = "Accounts and sessions. State-changing requests need an allowed Origin; authenticated ones also need the X-CSRF-Token header.")
    )
)]
pub struct ApiDoc;

/// Serves the OpenAPI document.
pub async fn openapi_json() -> Json<utoipa::openapi::OpenApi> {
    Json(ApiDoc::openapi())
}
