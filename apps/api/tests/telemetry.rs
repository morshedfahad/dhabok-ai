//! The acceptance check from Phase 1: one request ID appears in the response
//! header, the JSON log line and the exported trace span, and an incoming
//! W3C `traceparent` is joined rather than replaced.
//!
//! This lives in its own test binary because `tracing` caches callsite
//! interest per process, and parallel tests without a subscriber can disable
//! logging for the callsites this test depends on.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use dhabok_api::app;
use dhabok_api::config::HttpSettings;
use dhabok_api::state::AppState;
use http_body_util::BodyExt as _;
use serde_json::Value;
use tower::ServiceExt as _;

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Capture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Ok(mut inner) = self.0.lock() {
            inner.extend_from_slice(buf);
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Capture {
    type Writer = Self;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

#[tokio::test(flavor = "current_thread")]
async fn request_id_appears_in_response_log_and_span() {
    use opentelemetry::trace::TracerProvider as _;
    use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider};
    use tracing_subscriber::layer::SubscriberExt as _;

    opentelemetry::global::set_text_map_propagator(
        opentelemetry_sdk::propagation::TraceContextPropagator::new(),
    );
    let exporter = InMemorySpanExporter::default();
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(exporter.clone())
        .build();
    let logs = Capture::default();
    let subscriber = tracing_subscriber::registry()
        .with(tracing_opentelemetry::layer().with_tracer(provider.tracer("test")))
        .with(
            tracing_subscriber::fmt::layer()
                .json()
                .flatten_event(true)
                .with_current_span(true)
                .with_writer(logs.clone()),
        );
    let _guard = tracing::subscriber::set_default(subscriber);

    // A caller-supplied traceparent must be joined, not replaced.
    let incoming_trace = "4bf92f3577b34da6a3ce929d0e0e4736";
    let req = Request::get("/api/v1/health")
        .header(
            "traceparent",
            format!("00-{incoming_trace}-00f067aa0ba902b7-01"),
        )
        .body(Body::empty())
        .unwrap_or_default();
    let app = app::build(
        AppState::new(vec![], Duration::from_millis(200)),
        &HttpSettings {
            bind_addr: ([127, 0, 0, 1], 0).into(),
            trust_incoming_request_id: false,
            request_timeout: Duration::from_secs(5),
            max_body_bytes: 1024,
            hsts: false,
        },
    );
    let res = app.oneshot(req).await.ok();
    let Some(res) = res else {
        panic!("request failed");
    };
    let status = res.status();
    let id = res
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let _ = res.into_body().collect().await;
    assert_eq!(status, StatusCode::OK);
    let _ = provider.force_flush();

    // Log line: "request completed" carries the request ID and trace ID.
    let text = logs
        .0
        .lock()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let line = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v["message"] == "request completed");
    let line = line.unwrap_or(Value::Null);
    assert_eq!(line["span"]["request_id"], id, "log line: {text}");
    assert_eq!(line["span"]["trace_id"], incoming_trace);

    // Exported span: same request ID attribute, same trace ID.
    let spans = exporter.get_finished_spans().unwrap_or_default();
    let span = spans.iter().find(|s| s.name == "GET /api/v1/health");
    let Some(span) = span else {
        panic!(
            "span not exported; got {:?}",
            spans.iter().map(|s| &s.name).collect::<Vec<_>>()
        );
    };
    assert_eq!(span.span_context.trace_id().to_string(), incoming_trace);
    let attr = span
        .attributes
        .iter()
        .find(|kv| kv.key.as_str() == "request_id")
        .map(|kv| kv.value.to_string());
    assert_eq!(attr, Some(id));
}
