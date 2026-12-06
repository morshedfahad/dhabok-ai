//! The standard API error envelope.
//!
//! Every error response from the API has the shape
//! `{ "error": { "code", "message", "request_id", "details"? } }`.
//! `message` is always safe to show to a user; internal causes are logged on
//! the server and never placed in the envelope (threat PLAT-4).

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// Stable, machine-readable error codes. Clients branch on these, never on
/// the human-readable message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    BadRequest,
    ValidationFailed,
    InvalidToken,
    Unauthenticated,
    InvalidCredentials,
    EmailNotVerified,
    /// Two-step verification is required before this request.
    MfaRequired,
    /// A two-step verification code is wrong, reused or expired.
    InvalidMfaCode,
    /// New accounts need an invitation (the sign-up policy).
    SignUpClosed,
    /// The organization doesn't have the module this belongs to.
    ModuleNotEnabled,
    /// The organization has no credits left.
    InsufficientCredits,
    Forbidden,
    NotFound,
    Conflict,
    PayloadTooLarge,
    RateLimited,
    Timeout,
    ServiceUnavailable,
    Internal,
}

impl ErrorCode {
    /// The HTTP status code that goes with this error code.
    #[must_use]
    pub const fn http_status(self) -> u16 {
        match self {
            Self::BadRequest | Self::InvalidToken => 400,
            Self::ValidationFailed => 422,
            Self::Unauthenticated | Self::InvalidCredentials => 401,
            Self::EmailNotVerified | Self::MfaRequired => 403,
            Self::InvalidMfaCode => 400,
            Self::SignUpClosed | Self::ModuleNotEnabled | Self::Forbidden => 403,
            Self::InsufficientCredits => 402,
            Self::NotFound => 404,
            Self::Conflict => 409,
            Self::PayloadTooLarge => 413,
            Self::RateLimited => 429,
            Self::Timeout => 504,
            Self::ServiceUnavailable => 503,
            Self::Internal => 500,
        }
    }

    /// A safe default message for the code.
    #[must_use]
    pub const fn default_message(self) -> &'static str {
        match self {
            Self::BadRequest => "The request is invalid.",
            Self::ValidationFailed => "Some fields are invalid.",
            Self::InvalidToken => "This link is invalid or has expired.",
            Self::Unauthenticated => "Authentication is required.",
            Self::InvalidCredentials => "The email or password is incorrect.",
            Self::EmailNotVerified => "Confirm your email address before signing in.",
            Self::MfaRequired => "Confirm it's you with two-step verification first.",
            Self::InvalidMfaCode => "That code is incorrect or has expired.",
            Self::SignUpClosed => "New accounts can only be created from an invitation.",
            Self::ModuleNotEnabled => "Your organization doesn't have this module.",
            Self::InsufficientCredits => "Your organization has no credits left.",
            Self::Forbidden => "You don't have permission to do this.",
            Self::NotFound => "The requested resource was not found.",
            Self::Conflict => "The request conflicts with the current state.",
            Self::PayloadTooLarge => "The request body is too large.",
            Self::RateLimited => "Too many requests. Try again later.",
            Self::Timeout => "The request took too long.",
            Self::ServiceUnavailable => "The service is temporarily unavailable.",
            Self::Internal => "Something went wrong on our side.",
        }
    }
}

/// The body inside the `error` key.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ErrorBody {
    pub code: ErrorCode,
    pub message: String,
    pub request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Option<Object>)]
    pub details: Option<serde_json::Value>,
}

/// The top-level error response.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ErrorEnvelope {
    pub error: ErrorBody,
}

impl ErrorEnvelope {
    /// Builds an envelope with the code's default message.
    #[must_use]
    pub fn new(code: ErrorCode, request_id: Option<String>) -> Self {
        Self::with_message(code, code.default_message(), request_id)
    }

    /// Builds an envelope with a custom, user-safe message.
    #[must_use]
    pub fn with_message(
        code: ErrorCode,
        message: impl Into<String>,
        request_id: Option<String>,
    ) -> Self {
        Self {
            error: ErrorBody {
                code,
                message: message.into(),
                request_id,
                details: None,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn envelope_serializes_to_the_documented_shape() {
        let env = ErrorEnvelope::new(ErrorCode::NotFound, Some("req-1".into()));
        let value = serde_json::to_value(&env).ok();
        assert_eq!(
            value,
            Some(json!({
                "error": {
                    "code": "not_found",
                    "message": "The requested resource was not found.",
                    "request_id": "req-1"
                }
            }))
        );
    }

    #[test]
    fn every_code_maps_to_an_error_status() {
        for code in [
            ErrorCode::BadRequest,
            ErrorCode::ValidationFailed,
            ErrorCode::InvalidToken,
            ErrorCode::Unauthenticated,
            ErrorCode::InvalidCredentials,
            ErrorCode::EmailNotVerified,
            ErrorCode::MfaRequired,
            ErrorCode::InvalidMfaCode,
            ErrorCode::Forbidden,
            ErrorCode::NotFound,
            ErrorCode::Conflict,
            ErrorCode::PayloadTooLarge,
            ErrorCode::RateLimited,
            ErrorCode::Timeout,
            ErrorCode::ServiceUnavailable,
            ErrorCode::Internal,
        ] {
            assert!((400..600).contains(&code.http_status()));
            assert!(!code.default_message().is_empty());
        }
    }
}
