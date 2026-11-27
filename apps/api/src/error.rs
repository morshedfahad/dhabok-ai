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
}

impl ApiError {
    #[must_use]
    pub const fn new(code: ErrorCode) -> Self {
        Self {
            code,
            message: None,
        }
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
        envelope_response(self.code, self.message)
    }
}

/// Builds an envelope response for the current request.
pub fn envelope_response(code: ErrorCode, message: Option<String>) -> Response {
    let request_id = request_context::current_request_id().map(|id| id.to_string());
    let envelope = match message {
        Some(msg) => ErrorEnvelope::with_message(code, msg, request_id),
        None => ErrorEnvelope::new(code, request_id),
    };
    let status =
        StatusCode::from_u16(code.http_status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(envelope)).into_response()
}

/// Maps an HTTP status to the closest error code.
#[must_use]
pub fn code_for_status(status: StatusCode) -> ErrorCode {
    match status.as_u16() {
        400 | 405 | 415 | 422 => ErrorCode::BadRequest,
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
