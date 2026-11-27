//! Logging and tracing setup (ADR-008).
//!
//! - Logs are JSON on stdout (or human-readable when configured).
//! - Every span gets an OpenTelemetry trace context, so log lines carry
//!   `trace_id` even when no exporter is configured.
//! - Spans are exported over OTLP only when an endpoint is set.
//! - W3C `traceparent` is the propagation format.

use opentelemetry::trace::TracerProvider as _;
use opentelemetry::{KeyValue, global};
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::propagation::TraceContextPropagator;
use opentelemetry_sdk::trace::SdkTracerProvider;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer, Registry};

/// How log lines are formatted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogFormat {
    Json,
    Pretty,
}

/// Telemetry settings.
#[derive(Clone, Debug)]
pub struct TelemetryConfig {
    pub service_name: String,
    pub service_version: String,
    pub environment: String,
    pub log_format: LogFormat,
    /// `RUST_LOG`-style filter, for example `info,dhabok_api=debug`.
    pub log_filter: String,
    /// OTLP gRPC endpoint, for example `http://otel-collector:4317`. `None` disables export.
    pub otlp_endpoint: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum TelemetryError {
    #[error("invalid log filter")]
    Filter,
    #[error("could not build the OTLP exporter")]
    Exporter,
    #[error("a global subscriber is already installed")]
    AlreadyInitialized,
}

/// Flushes pending spans when dropped. Keep it alive for the program's lifetime.
pub struct TelemetryGuard {
    provider: SdkTracerProvider,
}

impl Drop for TelemetryGuard {
    fn drop(&mut self) {
        // Best effort: an exporter that's down must not block shutdown.
        let _ = self.provider.shutdown();
    }
}

/// Builds the tracer provider. Without an endpoint it still creates trace
/// contexts (so IDs appear in logs) but exports nothing.
///
/// # Errors
/// Returns an error if the OTLP exporter can't be built.
pub fn build_tracer_provider(
    config: &TelemetryConfig,
) -> Result<SdkTracerProvider, TelemetryError> {
    let resource = Resource::builder()
        .with_service_name(config.service_name.clone())
        .with_attributes([
            KeyValue::new("service.version", config.service_version.clone()),
            KeyValue::new("deployment.environment.name", config.environment.clone()),
        ])
        .build();
    let mut builder = SdkTracerProvider::builder().with_resource(resource);
    if let Some(endpoint) = &config.otlp_endpoint {
        use opentelemetry_otlp::WithExportConfig as _;
        let exporter = opentelemetry_otlp::SpanExporter::builder()
            .with_tonic()
            .with_endpoint(endpoint.clone())
            .build()
            .map_err(|_| TelemetryError::Exporter)?;
        builder = builder.with_batch_exporter(exporter);
    }
    Ok(builder.build())
}

/// The `tracing` → OpenTelemetry bridge layer for a provider.
pub fn otel_layer<S>(provider: &SdkTracerProvider, service_name: &str) -> impl Layer<S> + use<S>
where
    S: tracing::Subscriber + for<'span> tracing_subscriber::registry::LookupSpan<'span>,
{
    tracing_opentelemetry::layer().with_tracer(provider.tracer(service_name.to_owned()))
}

/// Installs the global subscriber, propagator and tracer provider.
///
/// # Errors
/// Returns an error if the filter is invalid, the exporter can't be built or
/// a subscriber is already installed.
pub fn init(config: &TelemetryConfig) -> Result<TelemetryGuard, TelemetryError> {
    global::set_text_map_propagator(TraceContextPropagator::new());
    let provider = build_tracer_provider(config)?;
    global::set_tracer_provider(provider.clone());

    let filter = EnvFilter::try_new(&config.log_filter).map_err(|_| TelemetryError::Filter)?;
    let fmt_layer = match config.log_format {
        LogFormat::Json => tracing_subscriber::fmt::layer()
            .json()
            .flatten_event(true)
            .with_current_span(true)
            .with_span_list(false)
            .boxed(),
        LogFormat::Pretty => tracing_subscriber::fmt::layer().compact().boxed(),
    };

    Registry::default()
        .with(filter)
        .with(otel_layer(&provider, &config.service_name))
        .with(fmt_layer)
        .try_init()
        .map_err(|_| TelemetryError::AlreadyInitialized)?;

    Ok(TelemetryGuard { provider })
}

/// Header names that must never be logged or recorded on spans.
pub const SENSITIVE_HEADERS: &[&str] = &[
    "authorization",
    "cookie",
    "set-cookie",
    "proxy-authorization",
    "x-api-key",
    "x-csrf-token",
];
