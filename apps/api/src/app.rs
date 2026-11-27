//! Router assembly.

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::http::{HeaderName, HeaderValue, header};
use axum::middleware;
use axum::response::Response;
use axum::routing::get;
use platform_core::ErrorCode;
use tower_http::catch_panic::CatchPanicLayer;
use tower_http::set_header::SetResponseHeaderLayer;

use crate::config::HttpSettings;
use crate::error::{ApiError, envelope_response};
use crate::openapi;
use crate::request_context::{self, ContextSettings};
use crate::routes::health;
use crate::state::AppState;

/// The API's routes, without middleware.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/v1/health", get(health::health))
        .route("/api/v1/ready", get(health::ready))
        .route("/api/v1/openapi.json", get(openapi::openapi_json))
        .fallback(not_found)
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

    let mut router = routes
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
