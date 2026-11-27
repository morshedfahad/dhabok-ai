//! The OpenAPI document, generated from the handlers.

use axum::Json;
use platform_core::{ErrorBody, ErrorCode, ErrorEnvelope};
use utoipa::OpenApi;

use crate::routes::health;

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Dhabok AI API",
        description = "Dhabok AI platform API. Every error uses the `ErrorEnvelope` schema, and every response carries an `X-Request-Id` header."
    ),
    paths(health::health, health::ready),
    components(schemas(ErrorEnvelope, ErrorBody, ErrorCode)),
    tags((name = "system", description = "Health and readiness"))
)]
pub struct ApiDoc;

/// Serves the OpenAPI document.
pub async fn openapi_json() -> Json<utoipa::openapi::OpenApi> {
    Json(ApiDoc::openapi())
}
