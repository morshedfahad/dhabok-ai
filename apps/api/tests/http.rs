//! HTTP behaviour tests. They run the real router and middleware in-process,
//! with fake dependency checks, so they need no external services.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use axum::routing::get;
use dhabok_api::app;
use dhabok_api::config::HttpSettings;
use dhabok_api::state::AppState;
use http_body_util::BodyExt as _;
use infrastructure::{CheckError, DependencyCheck};
use serde_json::Value;
use tower::ServiceExt as _;

// ---------- helpers ----------

struct FakeCheck {
    name: &'static str,
    up: bool,
    delay: Duration,
}

#[async_trait]
impl DependencyCheck for FakeCheck {
    fn name(&self) -> &'static str {
        self.name
    }

    async fn check(&self) -> Result<(), CheckError> {
        tokio::time::sleep(self.delay).await;
        if self.up {
            Ok(())
        } else {
            Err(CheckError("fake failure".into()))
        }
    }
}

fn check(name: &'static str, up: bool) -> Arc<dyn DependencyCheck> {
    Arc::new(FakeCheck {
        name,
        up,
        delay: Duration::ZERO,
    })
}

fn settings(trust: bool) -> HttpSettings {
    HttpSettings {
        bind_addr: ([127, 0, 0, 1], 0).into(),
        trust_incoming_request_id: trust,
        request_timeout: Duration::from_millis(500),
        max_body_bytes: 16,
        hsts: false,
    }
}

fn app_with(checks: Vec<Arc<dyn DependencyCheck>>, trust: bool) -> Router {
    app::build(
        AppState::new(checks, Duration::from_millis(200)),
        &settings(trust),
    )
}

fn default_app() -> Router {
    app_with(vec![check("postgres", true), check("redis", true)], false)
}

async fn call(app: Router, req: Request<Body>) -> (StatusCode, axum::http::HeaderMap, Value) {
    let res = app.oneshot(req).await.ok().map(|r| r.into_parts());
    let Some((parts, body)) = res else {
        panic!("request failed");
    };
    let bytes = body
        .collect()
        .await
        .map(|b| b.to_bytes())
        .unwrap_or_default();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (parts.status, parts.headers, json)
}

fn get_req(uri: &str) -> Request<Body> {
    Request::get(uri).body(Body::empty()).unwrap_or_default()
}

fn request_id(headers: &axum::http::HeaderMap) -> String {
    headers
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

// ---------- health and request IDs ----------

#[tokio::test]
async fn health_returns_ok_with_a_request_id() {
    let (status, headers, body) = call(default_app(), get_req("/api/v1/health")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ok");
    assert_eq!(body["service"], "dhabok-api");

    let id = request_id(&headers);
    let parsed = uuid::Uuid::parse_str(&id).ok();
    assert_eq!(
        parsed.map(|u| u.get_version_num()),
        Some(7),
        "UUIDv7 expected"
    );
    assert_eq!(body["request_id"], id, "body and header must match");
}

#[tokio::test]
async fn incoming_request_id_is_ignored_unless_trusted() {
    let req = || {
        Request::get("/api/v1/health")
            .header("x-request-id", "upstream-123")
            .body(Body::empty())
            .unwrap_or_default()
    };

    let (_, headers, _) = call(app_with(vec![], false), req()).await;
    assert_ne!(request_id(&headers), "upstream-123");

    let (_, headers, _) = call(app_with(vec![], true), req()).await;
    assert_eq!(request_id(&headers), "upstream-123");
}

#[tokio::test]
async fn unsafe_trusted_request_id_is_replaced() {
    let req = Request::get("/api/v1/health")
        .header("x-request-id", "has spaces")
        .body(Body::empty())
        .unwrap_or_default();
    let (_, headers, _) = call(app_with(vec![], true), req).await;
    assert_ne!(request_id(&headers), "has spaces");
    assert!(!request_id(&headers).is_empty());
}

// ---------- readiness ----------

#[tokio::test]
async fn ready_when_every_dependency_is_up() {
    let (status, _, body) = call(default_app(), get_req("/api/v1/ready")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "ready");
    assert_eq!(body["checks"].as_array().map(Vec::len), Some(2));
}

#[tokio::test]
async fn not_ready_when_a_dependency_is_down_without_leaking_the_reason() {
    let app = app_with(vec![check("postgres", false), check("redis", true)], false);
    let (status, _, body) = call(app, get_req("/api/v1/ready")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["status"], "not_ready");
    assert_eq!(body["checks"][0]["status"], "down");
    assert!(!body.to_string().contains("fake failure"));
}

#[tokio::test]
async fn a_slow_dependency_counts_as_down() {
    let slow: Arc<dyn DependencyCheck> = Arc::new(FakeCheck {
        name: "slow",
        up: true,
        delay: Duration::from_secs(5),
    });
    let (status, _, body) = call(app_with(vec![slow], false), get_req("/api/v1/ready")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["checks"][0]["status"], "down");
}

// ---------- error envelope ----------

#[tokio::test]
async fn unknown_route_returns_the_error_envelope() {
    let (status, headers, body) = call(default_app(), get_req("/api/v1/nope")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "not_found");
    assert_eq!(body["error"]["request_id"], request_id(&headers));
}

#[tokio::test]
async fn wrong_method_returns_the_error_envelope() {
    let req = Request::post("/api/v1/health")
        .body(Body::empty())
        .unwrap_or_default();
    let (status, headers, body) = call(default_app(), req).await;
    assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(body["error"]["code"], "bad_request");
    assert!(headers.contains_key(header::ALLOW), "Allow header kept");
}

#[tokio::test]
async fn oversized_body_returns_413_envelope() {
    let routes = app::routes().route("/test/echo", axum::routing::post(|b: String| async { b }));
    let app = app::finish(
        routes,
        AppState::new(vec![], Duration::ZERO),
        &settings(false),
    );
    let req = Request::post("/test/echo")
        .body(Body::from("x".repeat(64)))
        .unwrap_or_default();
    let (status, _, body) = call(app, req).await;
    assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(body["error"]["code"], "payload_too_large");
}

#[tokio::test]
async fn slow_handler_times_out_with_envelope() {
    let routes = app::routes().route(
        "/test/slow",
        get(|| async {
            tokio::time::sleep(Duration::from_secs(5)).await;
            "late"
        }),
    );
    let app = app::finish(
        routes,
        AppState::new(vec![], Duration::ZERO),
        &settings(false),
    );
    let (status, _, body) = call(app, get_req("/test/slow")).await;
    assert_eq!(status, StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(body["error"]["code"], "timeout");
}

#[tokio::test]
async fn panics_become_a_generic_500_envelope() {
    #[allow(clippy::panic)]
    async fn boom() -> &'static str {
        panic!("secret internal detail")
    }
    let routes = app::routes().route("/test/panic", get(boom));
    let app = app::finish(
        routes,
        AppState::new(vec![], Duration::ZERO),
        &settings(false),
    );
    let (status, _, body) = call(app, get_req("/test/panic")).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(body["error"]["code"], "internal");
    assert!(!body.to_string().contains("secret internal detail"));
}

// ---------- security headers and OpenAPI ----------

#[tokio::test]
async fn security_headers_are_set() {
    let (_, headers, _) = call(default_app(), get_req("/api/v1/health")).await;
    assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    assert_eq!(headers[header::X_FRAME_OPTIONS], "DENY");
    assert_eq!(headers[header::REFERRER_POLICY], "no-referrer");
    assert!(headers.contains_key(header::CONTENT_SECURITY_POLICY));
    assert!(!headers.contains_key(header::STRICT_TRANSPORT_SECURITY));
}

#[tokio::test]
async fn openapi_document_lists_routes_and_error_schema() {
    let (status, _, body) = call(default_app(), get_req("/api/v1/openapi.json")).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["openapi"].as_str().is_some_and(|v| v.starts_with('3')));
    assert!(body["paths"]["/api/v1/health"]["get"].is_object());
    assert!(body["paths"]["/api/v1/ready"]["get"].is_object());
    assert!(body["components"]["schemas"]["ErrorEnvelope"].is_object());
}
