//! The OpenAPI document, generated from the handlers.

use axum::Json;
use platform_core::{ErrorBody, ErrorCode, ErrorEnvelope};
use utoipa::OpenApi;

use crate::routes::{
    admin, admin_ai, admin_modules, admin_settings, agent_chat, agents, auth, health, mfa, site,
    tenancy,
};

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Dhabok AI API",
        description = "Dhabok AI platform API. Every error uses the `ErrorEnvelope` schema, and every response carries an `X-Request-Id` header."
    ),
    paths(
        health::health,
        health::ready,
        site::site,
        site::logo,
        auth::sign_up,
        auth::verify_email,
        auth::resend_verification,
        auth::sign_in,
        auth::sign_out,
        auth::current_session,
        auth::forgot_password,
        auth::reset_password,
        mfa::status,
        mfa::enroll,
        mfa::confirm,
        mfa::verify,
        tenancy::list_tenants,
        tenancy::create_tenant,
        tenancy::get_tenant,
        tenancy::audit_events,
        tenancy::tenant_modules,
        tenancy::tenant_navigation,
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
        tenancy::add_team_member,
        tenancy::list_roles,
        agents::agent_options,
        agents::list_agents,
        agents::create_agent,
        agents::get_agent,
        agents::update_agent,
        agents::agent_versions,
        agents::restore_version,
        agent_chat::list_conversations,
        agent_chat::get_conversation,
        agent_chat::send_message,
        admin::me,
        admin::list_users,
        admin::get_user,
        admin::set_user_status,
        admin::list_tenants,
        admin::set_tenant_status,
        admin::list_roles,
        admin::audit_events,
        admin_settings::get_settings,
        admin_settings::update_site,
        admin_settings::update_email,
        admin_settings::reset_email,
        admin_settings::test_email,
        admin_settings::update_sign_up,
        admin_settings::list_languages,
        admin_settings::update_language,
        admin_ai::list_providers,
        admin_ai::create_provider,
        admin_ai::get_provider,
        admin_ai::update_provider,
        admin_ai::list_models,
        admin_ai::create_model,
        admin_ai::get_model,
        admin_ai::update_model,
        admin_ai::test_model,
        admin_ai::list_agent_templates,
        admin_ai::create_agent_template,
        admin_ai::get_agent_template,
        admin_ai::update_agent_template,
        admin_modules::list_modules,
        admin_modules::update_module,
        admin_modules::list_bundles,
        admin_modules::create_bundle,
        admin_modules::get_bundle,
        admin_modules::update_bundle,
        admin_modules::tenant_modules,
        admin_modules::grant_bundle,
        admin_modules::revoke_bundle,
        admin_modules::grant_module,
        admin_modules::revoke_module,
        admin_settings::get_branding,
        admin_settings::update_colors,
        admin_settings::upload_logo,
        admin_settings::delete_logo,
        admin_settings::list_templates,
        admin_settings::get_template,
        admin_settings::preview_template,
        admin_settings::publish_template
    ),
    components(schemas(ErrorEnvelope, ErrorBody, ErrorCode)),
    tags(
        (name = "system", description = "Health and readiness"),
        (name = "tenancy", description = "Tenants, workspaces, members, invitations, teams and the audit log. Resources outside the caller's reach answer 404."),
        (name = "agents", description = "Agents in a workspace, with versioned setups. Needs the organization's agents module."),
        (name = "admin", description = "Platform administration (the admin module). Platform staff only, and the session must have passed two-step verification. Each operation also needs its own `admin.*` permission."),
        (name = "auth", description = "Accounts and sessions. State-changing requests need an allowed Origin; authenticated ones also need the X-CSRF-Token header.")
    )
)]
pub struct ApiDoc;

/// Serves the OpenAPI document.
pub async fn openapi_json() -> Json<utoipa::openapi::OpenApi> {
    Json(ApiDoc::openapi())
}
