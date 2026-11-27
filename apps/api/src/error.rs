//! API errors rendered as the standard error envelope.

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use platform_core::{ErrorCode, ErrorEnvelope};

use crate::request_context;

/// An error returned by a handler. Internal causes are logged, never sent.
#[derive(Debug)]
pub struct ApiError {
    pub code: ErrorCode,
    pub message: Option<String>,
    pub details: Option<serde_json::Value>,
    /// Seconds for the `Retry-After` header (rate limiting).
    pub retry_after: Option<u64>,
}

impl ApiError {
    #[must_use]
    pub const fn new(code: ErrorCode) -> Self {
        Self {
            code,
            message: None,
            details: None,
            retry_after: None,
        }
    }

    /// Sets the `Retry-After` header, in seconds.
    #[must_use]
    pub const fn with_retry_after(mut self, seconds: u64) -> Self {
        self.retry_after = Some(seconds);
        self
    }

    /// Adds machine-readable details (for example, per-field validation codes).
    #[must_use]
    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = Some(details);
        self
    }

    /// An internal error. The cause is logged with the request's span; the
    /// client only sees a generic message and the request ID.
    pub fn internal(cause: &dyn std::error::Error) -> Self {
        tracing::error!(error = %cause, "internal error");
        Self::new(ErrorCode::Internal)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut response = envelope_with_details(self.code, self.message, self.details);
        if let Some(secs) = self.retry_after
            && let Ok(value) = axum::http::HeaderValue::from_str(&secs.to_string())
        {
            response
                .headers_mut()
                .insert(axum::http::header::RETRY_AFTER, value);
        }
        response
    }
}

/// Builds an envelope response for the current request.
pub fn envelope_response(code: ErrorCode, message: Option<String>) -> Response {
    envelope_with_details(code, message, None)
}

/// Builds an envelope response with optional details.
pub fn envelope_with_details(
    code: ErrorCode,
    message: Option<String>,
    details: Option<serde_json::Value>,
) -> Response {
    let request_id = request_context::current_request_id().map(|id| id.to_string());
    let mut envelope = match message {
        Some(msg) => ErrorEnvelope::with_message(code, msg, request_id),
        None => ErrorEnvelope::new(code, request_id),
    };
    envelope.error.details = details;
    let status =
        StatusCode::from_u16(code.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(envelope)).into_response()
}

/// Maps an HTTP status to the closest error code.
#[must_use]
pub fn code_for_status(status: StatusCode) -> ErrorCode {
    match status.as_u16() {
        400 | 405 | 415 => ErrorCode::BadRequest,
        422 => ErrorCode::ValidationFailed,
        401 => ErrorCode::Unauthenticated,
        403 => ErrorCode::Forbidden,
        404 => ErrorCode::NotFound,
        409 => ErrorCode::Conflict,
        413 => ErrorCode::PayloadTooLarge,
        429 => ErrorCode::RateLimited,
        408 | 504 => ErrorCode::Timeout,
        503 => ErrorCode::ServiceUnavailable,
        _ => ErrorCode::Internal,
    }
}
