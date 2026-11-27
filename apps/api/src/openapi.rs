//! The OpenAPI document, generated from the handlers.

use axum::Json;
use platform_core::{ErrorBody, ErrorCode, ErrorEnvelope};
use utoipa::OpenApi;

use crate::routes::{auth, health};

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
        auth::reset_password
    ),
    components(schemas(ErrorEnvelope, ErrorBody, ErrorCode)),
    tags(
        (name = "system", description = "Health and readiness"),
        (name = "auth", description = "Accounts and sessions. State-changing requests need an allowed Origin; authenticated ones also need the X-CSRF-Token header.")
    )
)]
pub struct ApiDoc;

/// Serves the OpenAPI document.
pub async fn openapi_json() -> Json<utoipa::openapi::OpenApi> {
    Json(ApiDoc::openapi())
}
