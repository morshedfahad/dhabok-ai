//! Router assembly.

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::handler::Handler as _;
use axum::http::{HeaderName, HeaderValue, header};
use axum::middleware;
use axum::response::Response;
use axum::routing::{delete, get, patch, post, put};
use platform_core::ErrorCode;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::set_header::SetResponseHeaderLayer;

use crate::config::HttpSettings;
use crate::error::{ApiError, envelope_response};
use crate::openapi;
use crate::request_context::{self, ContextSettings};
use crate::routes::{
    admin as admin_routes, admin_ai, admin_modules, admin_settings, agent_chat, agents, artifacts,
    auth as auth_routes, capabilities, connections, credits, customer_chat, departments, dropship,
    google_sign_in, health, help, knowledge, kotha, markets, mfa, monitoring, notifications,
    objectives, payments, shop, site, social, team, tenancy, tools, voice, workflows,
};
use crate::state::AppState;

/// The API's routes, without middleware.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/health", get(health::health))
        .route("/api/v1/ready", get(health::ready))
        .route("/api/v1/openapi.json", get(openapi::openapi_json))
        .route("/api/v1/site", get(site::site))
        .route("/api/v1/help", get(help::get_help))
        .route("/api/v1/help/contact", post(help::contact))
        .route(
            "/api/v1/tenants/{tenant_id}/markets",
            get(markets::list_markets),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/markets/{market}/watchlist",
            get(markets::watchlist).post(markets::watch),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/markets/{market}/watchlist/{symbol}",
            delete(markets::unwatch),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/markets/{market}/symbols/{symbol}",
            get(markets::symbol),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/markets/{market}/alerts",
            get(markets::alerts).post(markets::add_alert),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/markets/{market}/alerts/{alert_id}",
            delete(markets::delete_alert),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/markets/{market}/practice",
            get(markets::practice),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/markets/{market}/practice/trades",
            post(markets::trade),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/markets/{market}/practice/reset",
            post(markets::reset),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/shop",
            get(shop::page).put(shop::update),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/shop/products",
            post(shop::create_product),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/shop/products/{product_id}",
            put(shop::update_product).delete(shop::delete_product),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/shop/products/{product_id}/image",
            get(shop::image)
                .put(shop::upload_image.layer(DefaultBodyLimit::max(shop::IMAGE_BODY_MAX))),
        )
        .route("/api/v1/tenants/{tenant_id}/shop/orders", get(shop::orders))
        .route(
            "/api/v1/tenants/{tenant_id}/shop/suppliers/{provider}",
            put(dropship::save_supplier),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/shop/suppliers/{provider}/products",
            get(dropship::search),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/shop/suppliers/{provider}/import",
            post(dropship::import),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/shop/suppliers/{provider}/picture",
            get(dropship::picture),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/shop/orders/{order_id}/supplier/{provider}",
            post(dropship::send_order),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/shop/connections/{provider}",
            put(shop::save_connection),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/shop/connections/{provider}/sync",
            post(shop::sync_now),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/shop/orders/{order_id}",
            put(shop::update_order),
        )
        .route("/api/v1/public/shops/{key}", get(shop::storefront))
        .route(
            "/api/v1/public/shops/{key}/products/{product_id}/image",
            get(shop::public_image),
        )
        .route("/api/v1/public/shops/{key}/orders", post(shop::place_order))
        .route("/api/v1/public/shop-orders/{token}", get(shop::buyer_order))
        .route("/api/v1/public/shop-orders/{token}/pay", post(shop::pay))
        .route(
            "/api/v1/payments/callbacks/shop/{order_id}/sslcommerz/{outcome}",
            post(shop::sslcommerz_return),
        )
        .route(
            "/api/v1/payments/callbacks/shop/{order_id}/sslcommerz-ipn",
            post(shop::sslcommerz_ipn),
        )
        .route(
            "/api/v1/payments/callbacks/shop/{order_id}/bkash",
            get(shop::bkash_return),
        )
        .route("/api/v1/tenants/{tenant_id}/social", get(social::page))
        .route(
            "/api/v1/tenants/{tenant_id}/social/connect/meta",
            post(social::connect_meta),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/social/connect/{platform}",
            post(social::connect_other),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/social/accounts/{account_id}",
            patch(social::update_account).delete(social::remove_account),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/social/posts",
            get(social::posts).post(social::create_post),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/social/posts/{post_id}",
            put(social::update_post),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/social/posts/{post_id}/decision",
            post(social::decide_post),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/social/media",
            post(social::upload_media.layer(DefaultBodyLimit::max(social::MEDIA_BODY_MAX))),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/social/media/{media_id}",
            get(social::media),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/social/write",
            post(social::write),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/social/picture",
            post(social::picture),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/social/comments",
            get(social::comments),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/social/comments/{comment_id}/reply",
            post(social::reply),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/social/comments/{comment_id}/decision",
            post(social::decide_reply),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/social/comments/{comment_id}/suggest",
            post(social::suggest),
        )
        .route("/api/v1/tenants/{tenant_id}/kotha-ko", get(kotha::status))
        .route(
            "/api/v1/tenants/{tenant_id}/kotha-ko/messages",
            post(kotha::message.layer(DefaultBodyLimit::max(kotha::BODY_MAX))),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/kotha-ko/live",
            get(kotha::live),
        )
        .route("/api/v1/tenants/{tenant_id}/voice", get(voice::status))
        .route(
            "/api/v1/tenants/{tenant_id}/voice/transcribe",
            post(voice::transcribe.layer(DefaultBodyLimit::max(voice::BODY_MAX))),
        )
        .route(
            "/api/v1/tenants/{tenant_id}/voice/speak",
            post(voice::speak),
        )
        .route("/api/v1/notifications", get(notifications::list))
        .route("/api/v1/notifications/read", post(notifications::mark_read))
        .route(
            "/api/v1/notifications/settings",
            get(notifications::settings).put(notifications::set_settings),
        )
        .route(
            "/api/v1/public/chat/{key}",
            get(customer_chat::public_widget),
        )
        .route(
            "/api/v1/public/chat/{key}/conversations",
            post(customer_chat::start),
        )
        .route(
            "/api/v1/public/chat/{key}/conversations/{conversation_id}",
            get(customer_chat::thread),
        )
        .route(
            "/api/v1/public/chat/{key}/conversations/{conversation_id}/messages",
            post(customer_chat::send),
        )
        .route(
            "/api/v1/webhooks/meta",
            get(customer_chat::meta_webhook_check).post(customer_chat::meta_webhook),
        )
        .route("/api/v1/site/logo/{variant}", get(site::logo))
        .nest("/api/v1/auth", auth_router())
        .merge(tenancy_router())
        .nest("/api/v1/admin", admin_router())
        .fallback(not_found)
}

/// `/api/v1/auth`. Every state-changing request must come from an allowed origin.
fn auth_router() -> Router<AppState> {
    Router::new()
        .route("/sign-up", post(auth_routes::sign_up))
        .route("/verify-email", post(auth_routes::verify_email))
        .route(
            "/verify-email/resend",
            post(auth_routes::resend_verification),
        )
        .route("/sign-in", post(auth_routes::sign_in))
        .route("/sign-out", post(auth_routes::sign_out))
        .route("/session", get(auth_routes::current_session))
        .route("/email-code", post(auth_routes::send_email_code))
        .route(
            "/email-code/sign-in",
            post(auth_routes::sign_in_with_email_code),
        )
        .route("/google/start", get(google_sign_in::start))
        .route("/google/callback", get(google_sign_in::callback))
        .route("/password/forgot", post(auth_routes::forgot_password))
        .route("/password/reset", post(auth_routes::reset_password))
        .route("/mfa", get(mfa::status))
        .route("/mfa/enroll", post(mfa::enroll))
        .route("/mfa/enroll/confirm", post(mfa::confirm))
        .route("/mfa/verify", post(mfa::verify))
        .route("/mfa/disable", post(mfa::disable))
}

/// `/api/v1/admin`: the admin module. Staff only, with two-step verification.
fn admin_router() -> Router<AppState> {
    Router::new()
        .route("/me", get(admin_routes::me))
        .route("/users", get(admin_routes::list_users))
        .route("/users/{user_id}", get(admin_routes::get_user))
        .route(
            "/users/{user_id}/status",
            post(admin_routes::set_user_status),
        )
        .route("/tenants", get(admin_routes::list_tenants))
        .route(
            "/tenants/{tenant_id}/status",
            post(admin_routes::set_tenant_status),
        )
        .route(
            "/tenants/{tenant_id}/modules",
            get(admin_modules::tenant_modules),
        )
        .route(
            "/tenants/{tenant_id}/credits",
            get(credits::admin_tenant_credits).post(credits::adjust),
        )
        .route(
            "/knowledge/settings",
            get(knowledge::get_settings).put(knowledge::update_settings),
        )
        .route(
            "/workflows/settings",
            get(workflows::get_settings).put(workflows::update_settings),
        )
        .route(
            "/workflows/templates",
            get(workflows::admin_list_templates).post(workflows::admin_create_template),
        )
        .route(
            "/workflows/templates/{template_id}",
            put(workflows::admin_update_template),
        )
        .route(
            "/capabilities",
            get(capabilities::list).post(capabilities::create),
        )
        .route("/capabilities/{capability_id}", put(capabilities::update))
        .route("/workforce/memory", get(artifacts::admin_memory))
        .route(
            "/workforce/settings",
            get(departments::admin_settings).put(departments::admin_update_settings),
        )
        .route("/workforce/runtime", get(departments::admin_runtime))
        .route("/help", get(help::admin_get).put(help::admin_update))
        .route("/markets", get(markets::admin_list))
        .route("/markets/{market}", put(markets::admin_update))
        .route("/markets/{market}/test", post(markets::admin_test))
        .route("/support-requests", get(help::admin_requests))
        .route(
            "/support-requests/{request_id}/{state}",
            post(help::admin_set_state),
        )
        .route(
            "/department-templates",
            get(departments::admin_list).post(departments::admin_create),
        )
        .route(
            "/department-templates/{template_id}",
            put(departments::admin_update),
        )
        .route("/tools", get(tools::list).post(tools::create))
        .route(
            "/tools/settings",
            get(tools::get_settings).put(tools::update_settings),
        )
        .route("/tools/{tool_id}", put(tools::update))
        .route("/tools/mcp/discover", post(tools::mcp_discover))
        .route("/tools/mcp/import", post(tools::mcp_import))
        .route(
            "/connectors/google",
            get(connections::admin_get).put(connections::admin_update),
        )
        .route("/social-apps", get(social::admin_apps))
        .route("/social-apps/{provider}", put(social::admin_update_app))
        .route("/monitoring/summary", get(monitoring::admin_summary))
        .route("/monitoring/growth", get(monitoring::admin_growth))
        .route("/monitoring/alerts", get(monitoring::admin_alerts))
        .route(
            "/monitoring/alerts/{kind}",
            put(monitoring::admin_update_alert),
        )
        .route("/billing/payment-providers", get(payments::admin_providers))
        .route(
            "/billing/payment-providers/{kind}",
            put(payments::admin_update_provider),
        )
        .route(
            "/billing/credit-packs",
            get(payments::admin_packs).post(payments::admin_create_pack),
        )
        .route(
            "/billing/credit-packs/{pack_id}",
            put(payments::admin_update_pack),
        )
        .route("/billing/payment-orders", get(payments::admin_orders))
        .route(
            "/billing/credits",
            get(credits::get_settings).put(credits::update_settings),
        )
        .route(
            "/tenants/{tenant_id}/bundles/{bundle_id}",
            put(admin_modules::grant_bundle).delete(admin_modules::revoke_bundle),
        )
        .route(
            "/tenants/{tenant_id}/modules/{key}",
            put(admin_modules::grant_module).delete(admin_modules::revoke_module),
        )
        .route("/modules", get(admin_modules::list_modules))
        .route("/modules/{key}", put(admin_modules::update_module))
        .route(
            "/bundles",
            get(admin_modules::list_bundles).post(admin_modules::create_bundle),
        )
        .route(
            "/bundles/{bundle_id}",
            get(admin_modules::get_bundle).put(admin_modules::update_bundle),
        )
        .route(
            "/ai/providers",
            get(admin_ai::list_providers).post(admin_ai::create_provider),
        )
        .route(
            "/ai/providers/{provider_id}",
            get(admin_ai::get_provider).put(admin_ai::update_provider),
        )
        .route(
            "/ai/models",
            get(admin_ai::list_models).post(admin_ai::create_model),
        )
        .route(
            "/ai/models/{model_id}",
            get(admin_ai::get_model).put(admin_ai::update_model),
        )
        .route("/ai/models/{model_id}/test", post(admin_ai::test_model))
        .route(
            "/ai/agent-templates",
            get(admin_ai::list_agent_templates).post(admin_ai::create_agent_template),
        )
        .route(
            "/ai/agent-templates/{template_id}",
            get(admin_ai::get_agent_template).put(admin_ai::update_agent_template),
        )
        .route("/roles", get(admin_routes::list_roles))
        .route("/audit-events", get(admin_routes::audit_events))
        .route("/settings", get(admin_settings::get_settings))
        .route("/settings/site", put(admin_settings::update_site))
        .route(
            "/settings/email",
            put(admin_settings::update_email).delete(admin_settings::reset_email),
        )
        .route("/settings/email/test", post(admin_settings::test_email))
        .route("/settings/sign-up", put(admin_settings::update_sign_up))
        .route("/languages", get(admin_settings::list_languages))
        .route("/languages/{code}", put(admin_settings::update_language))
        .route("/branding", get(admin_settings::get_branding))
        .route("/branding/colors", put(admin_settings::update_colors))
        .route(
            "/branding/logo/{variant}",
            put(admin_settings::upload_logo).delete(admin_settings::delete_logo),
        )
        .route("/email-templates", get(admin_settings::list_templates))
        .route(
            "/email-templates/{key}/{locale}",
            get(admin_settings::get_template).post(admin_settings::publish_template),
        )
        .route(
            "/email-templates/{key}/{locale}/preview",
            post(admin_settings::preview_template),
        )
}

/// Tenants, workspaces, members, invitations, teams, audit and agents.
fn tenancy_router() -> Router<AppState> {
    const T: &str = "/api/v1/tenants/{tenant_id}";
    Router::new()
        .route(
            "/api/v1/tenants",
            get(tenancy::list_tenants).post(tenancy::create_tenant),
        )
        .route(T, get(tenancy::get_tenant))
        .route(&format!("{T}/audit-events"), get(tenancy::audit_events))
        .route(&format!("{T}/modules"), get(tenancy::tenant_modules))
        .route(&format!("{T}/navigation"), get(tenancy::tenant_navigation))
        .route(
            &format!("{T}/workspaces"),
            get(tenancy::list_workspaces).post(tenancy::create_workspace),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}"),
            get(tenancy::get_workspace),
        )
        .route(&format!("{T}/members"), get(tenancy::list_members))
        .route(
            &format!("{T}/invitations"),
            get(tenancy::list_invitations).post(tenancy::create_invitation),
        )
        .route(
            &format!("{T}/invitations/{{invitation_id}}"),
            delete(tenancy::revoke_invitation),
        )
        .route("/api/v1/roles", get(tenancy::list_roles))
        .route(
            "/api/v1/invitations/accept",
            post(tenancy::accept_invitation),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/teams"),
            get(tenancy::list_teams).post(tenancy::create_team),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/teams/{{team_id}}/members"),
            post(tenancy::add_team_member),
        )
        .route(&format!("{T}/agent-options"), get(agents::agent_options))
        .route(&format!("{T}/connections"), get(connections::list))
        .route(&format!("{T}/monitoring/summary"), get(monitoring::summary))
        .route(&format!("{T}/monitoring/runs"), get(monitoring::runs))
        .route(&format!("{T}/monitoring/runs/{{kind}}/{{run_id}}"), get(monitoring::trace))
        .route(&format!("{T}/monitoring/alerts"), get(monitoring::alerts))
        .route(&format!("{T}/monitoring/alerts/{{kind}}"), put(monitoring::update_alert))
        .route(
            &format!("{T}/connections/google"),
            post(connections::start).delete(connections::disconnect),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/agents"),
            get(agents::list_agents).post(agents::create_agent),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/agents/match"),
            post(agents::match_agents),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/agents/{{agent_id}}"),
            get(agents::get_agent).put(agents::update_agent),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/agents/{{agent_id}}/versions"),
            get(agents::agent_versions),
        )
        .route(
            &format!(
                "{T}/workspaces/{{workspace_id}}/agents/{{agent_id}}/versions/{{version}}/restore"
            ),
            post(agents::restore_version),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/agents/{{agent_id}}/limit"),
            put(team::set_limit),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/agents/{{agent_id}}/replace"),
            post(team::replace),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/agents/{{agent_id}}/{{action}}"),
            post(team::control),
        )
        .route(
            &format!(
                "{T}/workspaces/{{workspace_id}}/objectives/{{objective_id}}/tasks/{{task_id}}/comments"
            ),
            get(team::comments).post(team::add_comment),
        )
        .route(
            &format!(
                "{T}/workspaces/{{workspace_id}}/objectives/{{objective_id}}/tasks/{{task_id}}/reassign"
            ),
            post(team::reassign),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/chat-widgets"),
            get(customer_chat::list_widgets).post(customer_chat::create_widget),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/chat-widgets/{{widget_id}}"),
            put(customer_chat::update_widget),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/visitor-conversations"),
            get(customer_chat::inbox),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/visitor-conversations/{{conversation_id}}"),
            get(customer_chat::get_conversation),
        )
        .route(
            &format!(
                "{T}/workspaces/{{workspace_id}}/visitor-conversations/{{conversation_id}}/reply"
            ),
            post(customer_chat::reply),
        )
        .route(
            &format!(
                "{T}/workspaces/{{workspace_id}}/visitor-conversations/{{conversation_id}}/{{action}}"
            ),
            post(customer_chat::act),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/agents/{{agent_id}}/conversations"),
            get(agent_chat::list_conversations),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/agents/{{agent_id}}/conversations/{{conversation_id}}"),
            get(agent_chat::get_conversation),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/agents/{{agent_id}}/chat"),
            post(agent_chat::send_message),
        )
        .route(&format!("{T}/credits"), get(credits::tenant_credits))
        .route(
            &format!("{T}/billing/purchase-options"),
            get(payments::purchase_options),
        )
        .route(
            &format!("{T}/payment-orders"),
            get(payments::list_orders).post(payments::start_purchase),
        )
        .route(
            &format!("{T}/payment-orders/{{order_id}}"),
            get(payments::get_order),
        )
        .route(
            "/api/v1/payments/callbacks/sslcommerz/ipn",
            post(payments::sslcommerz_ipn),
        )
        .route(
            "/api/v1/payments/callbacks/sslcommerz/{order_id}/{outcome}",
            post(payments::sslcommerz_return),
        )
        .route(
            "/api/v1/connections/google/callback",
            get(connections::callback),
        )
        .route(
            "/api/v1/connections/meta/callback",
            get(social::meta_callback),
        )
        .route(
            "/api/v1/connections/{platform}/callback",
            get(social::other_callback),
        )
        .route(
            "/api/v1/public/social-media/{token}",
            get(social::public_media),
        )
        .route(
            "/api/v1/payments/callbacks/stripe",
            post(payments::stripe_webhook),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/knowledge"),
            get(knowledge::list_documents).post(
                knowledge::upload_document
                    .layer(DefaultBodyLimit::max(knowledge::UPLOAD_BODY_MAX)),
            ),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/knowledge/{{document_id}}"),
            delete(knowledge::remove_document),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/knowledge/{{document_id}}/file"),
            get(knowledge::download_document),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/objectives"),
            get(objectives::list).post(objectives::create),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/approvals"),
            get(objectives::inbox),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/objectives/{{objective_id}}"),
            get(objectives::get),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/objectives/{{objective_id}}/confirm"),
            post(objectives::confirm),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/objectives/{{objective_id}}/cancel"),
            post(objectives::cancel),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/objectives/{{objective_id}}/replan"),
            post(objectives::replan),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/objectives/{{objective_id}}/budget"),
            post(objectives::raise_budget),
        )
        .route(
            &format!(
                "{T}/workspaces/{{workspace_id}}/objectives/{{objective_id}}/approvals/{{approval_id}}"
            ),
            post(objectives::decide),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/objectives/{{objective_id}}/again"),
            post(objectives::again),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/artifacts"),
            get(artifacts::list).post(artifacts::create_text),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/artifacts/upload"),
            post(artifacts::upload_new.layer(DefaultBodyLimit::max(artifacts::UPLOAD_BODY_MAX))),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/artifacts/{{artifact_id}}"),
            get(artifacts::get).put(artifacts::update),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/artifacts/{{artifact_id}}/upload"),
            post(
                artifacts::upload_version
                    .layer(DefaultBodyLimit::max(artifacts::UPLOAD_BODY_MAX)),
            ),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/artifacts/{{artifact_id}}/versions"),
            post(artifacts::save_text),
        )
        .route(
            &format!(
                "{T}/workspaces/{{workspace_id}}/artifacts/{{artifact_id}}/versions/{{version}}/file"
            ),
            get(artifacts::download),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/agents/{{agent_id}}/memories"),
            get(artifacts::memories).delete(artifacts::forget_all),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/agents/{{agent_id}}/memories/{{memory_id}}"),
            delete(artifacts::forget_one),
        )
        .route(
            &format!("{T}/department-templates"),
            get(departments::templates),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/departments"),
            get(departments::list).post(departments::create),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/departments/{{department_id}}"),
            put(departments::update),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/departments/{{department_id}}/members"),
            put(departments::set_members),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/objective-schedules"),
            get(objectives::list_schedules).post(objectives::create_schedule),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/objective-schedules/{{schedule_id}}"),
            put(objectives::update_schedule).delete(objectives::remove_schedule),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/workflows"),
            get(workflows::list_workflows).post(workflows::create_workflow),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/workflows/{{workflow_id}}"),
            get(workflows::get_workflow).put(workflows::update_workflow),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/workflows/{{workflow_id}}/runs"),
            get(workflows::list_runs).post(workflows::start_run),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/workflow-runs/{{run_id}}"),
            get(workflows::get_run),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/workflow-runs/{{run_id}}/cancel"),
            post(workflows::cancel_run),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/workflow-templates"),
            get(workflows::list_templates),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/workflows/{{workflow_id}}/schedules"),
            get(workflows::list_schedules).post(workflows::create_schedule),
        )
        .route(
            &format!("{T}/workspaces/{{workspace_id}}/workflow-schedules/{{schedule_id}}"),
            put(workflows::update_schedule).delete(workflows::remove_schedule),
        )
}

async fn not_found() -> ApiError {
    ApiError::new(ErrorCode::NotFound)
}

/// Adds state and the middleware stack to a set of routes.
pub fn finish(routes: Router<AppState>, state: AppState, http: &HttpSettings) -> Router {
    let context = ContextSettings {
        trust_incoming_request_id: http.trust_incoming_request_id,
        request_timeout: http.request_timeout,
    };

    let origin_check =
        middleware::from_fn_with_state(state.clone(), crate::auth::require_allowed_origin);
    let mut router = routes
        .route_layer(origin_check)
        .with_state(state)
        .layer(DefaultBodyLimit::max(http.max_body_bytes))
        .layer(security_header(header::X_CONTENT_TYPE_OPTIONS, "nosniff"))
        .layer(security_header(header::X_FRAME_OPTIONS, "DENY"))
        .layer(security_header(header::REFERRER_POLICY, "no-referrer"))
        .layer(security_header(
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; frame-ancestors 'none'",
        ))
        .layer(security_header(header::CACHE_CONTROL, "no-store"));
    if http.hsts {
        router = router.layer(security_header(
            header::STRICT_TRANSPORT_SECURITY,
            "max-age=63072000; includeSubDomains",
        ));
    }
    router
        .layer(CatchPanicLayer::custom(panic_response))
        .layer(middleware::from_fn_with_state(
            context,
            request_context::middleware,
        ))
}

/// The complete application.
pub fn build(state: AppState, http: &HttpSettings) -> Router {
    finish(routes(), state, http)
}

fn security_header(name: HeaderName, value: &'static str) -> SetResponseHeaderLayer<HeaderValue> {
    SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value))
}

fn panic_response(_: Box<dyn std::any::Any + Send + 'static>) -> Response {
    tracing::error!("handler panicked");
    envelope_response(ErrorCode::Internal, None)
}
