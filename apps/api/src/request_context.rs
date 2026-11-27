//! Per-request context, observability and safety middleware.
//!
//! For every request this middleware:
//! 1. picks the request ID (a trusted upstream's, or a new UUIDv7);
//! 2. opens the `http.request` span, joined to an incoming W3C `traceparent`;
//! 3. records `request_id` and `trace_id` on the span, so both appear in every
//!    log line and in the exported trace;
//! 4. enforces the request timeout;
//! 5. turns bare error responses (404, 405, 413 …) into the error envelope;
//! 6. logs one completion line and returns `X-Request-Id`.
//!
//! Headers, query strings and bodies are never logged (threat AGT-7).

use std::time::{Duration, Instant};

use axum::extract::{Request, State};
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderMap, HeaderName, HeaderValue};
use axum::middleware::Next;
use axum::response::Response;
use opentelemetry::propagation::Extractor;
use opentelemetry::trace::TraceContextExt as _;
use platform_core::{ErrorCode, RequestId};
use tracing::Instrument as _;
use tracing_opentelemetry::OpenTelemetrySpanExt as _;

use crate::error::{code_for_status, envelope_response};

pub static REQUEST_ID_HEADER: HeaderName = HeaderName::from_static("x-request-id");

tokio::task_local! {
    static REQUEST_ID: RequestId;
}

/// The request ID of the request being handled, if any.
#[must_use]
pub fn current_request_id() -> Option<RequestId> {
    REQUEST_ID.try_with(Clone::clone).ok()
}

/// Settings the middleware needs.
#[derive(Clone, Debug)]
pub struct ContextSettings {
    pub trust_incoming_request_id: bool,
    pub request_timeout: Duration,
}

struct HeaderExtractor<'a>(&'a HeaderMap);

impl Extractor for HeaderExtractor<'_> {
    fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).and_then(|v| v.to_str().ok())
    }

    fn keys(&self) -> Vec<&str> {
        self.0.keys().map(HeaderName::as_str).collect()
    }
}

fn pick_request_id(headers: &HeaderMap, trust_incoming: bool) -> RequestId {
    if !trust_incoming {
        return RequestId::generate();
    }
    headers
        .get(&REQUEST_ID_HEADER)
        .and_then(|v| v.to_str().ok())
        .and_then(RequestId::parse_trusted)
        .unwrap_or_else(RequestId::generate)
}

/// The request-context middleware. See the module docs.
pub async fn middleware(
    State(settings): State<ContextSettings>,
    mut req: Request,
    next: Next,
) -> Response {
    let request_id = pick_request_id(req.headers(), settings.trust_incoming_request_id);
    if let Ok(value) = HeaderValue::from_str(request_id.as_str()) {
        req.headers_mut().insert(REQUEST_ID_HEADER.clone(), value);
    }

    let span = tracing::info_span!(
        "http.request",
        otel.name = %format!("{} {}", req.method(), req.uri().path()),
        http.request.method = %req.method(),
        url.path = %req.uri().path(),
        request_id = %request_id,
        trace_id = tracing::field::Empty,
        http.response.status_code = tracing::field::Empty,
    );
    let parent = opentelemetry::global::get_text_map_propagator(|p| {
        p.extract(&HeaderExtractor(req.headers()))
    });
    let _ = span.set_parent(parent);
    let trace_id = span.context().span().span_context().trace_id();
    if trace_id != opentelemetry::trace::TraceId::INVALID {
        span.record("trace_id", tracing::field::display(trace_id));
    }

    let started = Instant::now();
    let rid = request_id.clone();
    let response = REQUEST_ID
        .scope(request_id.clone(), async move {
            let outcome = tokio::time::timeout(settings.request_timeout, next.run(req)).await;
            let response = match outcome {
                Ok(response) => response,
                Err(_) => {
                    tracing::warn!("request timed out");
                    envelope_response(ErrorCode::Timeout, None)
                }
            };
            ensure_envelope(response)
        })
        .instrument(span.clone())
        .await;

    let mut response = response;
    span.record("http.response.status_code", response.status().as_u16());
    span.in_scope(|| {
        tracing::info!(
            status = response.status().as_u16(),
            latency_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            "request completed"
        );
    });
    if let Ok(value) = HeaderValue::from_str(rid.as_str()) {
        response
            .headers_mut()
            .insert(REQUEST_ID_HEADER.clone(), value);
    }
    response
}

/// Replaces non-JSON error bodies (from the router or body limits) with the
/// standard envelope, so every error has the same shape.
fn ensure_envelope(response: Response) -> Response {
    let status = response.status();
    if !(status.is_client_error() || status.is_server_error()) {
        return response;
    }
    let is_json = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/json"));
    if is_json {
        return response;
    }
    let mut replacement = envelope_response(code_for_status(status), None);
    *replacement.status_mut() = status;
    // Keep headers such as `Allow` on 405 responses.
    for (name, value) in response.headers() {
        if name != CONTENT_TYPE && name != axum::http::header::CONTENT_LENGTH {
            replacement
                .headers_mut()
                .insert(name.clone(), value.clone());
        }
    }
    replacement
}
