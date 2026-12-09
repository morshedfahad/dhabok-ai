//! Two-step verification under `/api/v1/auth/mfa`.
//!
//! Enrollment: `POST /enroll` returns a secret and an `otpauth://` link for a
//! QR code; `POST /enroll/confirm` with the first code from the app finishes
//! it and returns ten one-time recovery codes. Afterwards, `POST /verify`
//! with a code from the app (or a recovery code) marks the current session as
//! verified. Platform staff need a verified session for every admin request.

use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse as _, Response};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::auth::{AnySession, ClientMeta, Limit, RequireSession, auth_state, enforce};
use crate::error::ApiError;
use crate::state::AppState;

const FIFTEEN_MINUTES: Duration = Duration::from_secs(15 * 60);

/// Two-step verification status of the signed-in account and session.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct MfaStatusView {
    /// An authenticator app is set up.
    pub enrolled: bool,
    /// This session has passed two-step verification.
    pub session_verified: bool,
    pub recovery_codes_left: i64,
}

/// Shown once: add it to an authenticator app.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct EnrollmentView {
    /// Base32 secret for typing in by hand.
    pub secret: String,
    /// `otpauth://` link to show as a QR code.
    pub otpauth_uri: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CodeRequest {
    /// Six digits from the app, or a recovery code like `abcd-efgh-ijkl`.
    pub code: String,
}

/// Shown once: keep them somewhere safe. Each works once.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct RecoveryCodesView {
    pub recovery_codes: Vec<String>,
}

/// Per-account and per-IP limits for code checks (6 digits must not be guessable).
async fn limit_code_checks(
    state: &AppState,
    user: uuid::Uuid,
    meta: &ClientMeta,
) -> Result<(), ApiError> {
    enforce(
        auth_state(state)?,
        &[
            Limit {
                key: format!("mfa-user:{user}"),
                max: 10,
                window: FIFTEEN_MINUTES,
            },
            Limit {
                key: format!("mfa-ip:{}", meta.ip_key()),
                max: 30,
                window: FIFTEEN_MINUTES,
            },
        ],
    )
    .await
}

/// Two-step verification status.
#[utoipa::path(get, path = "/api/v1/auth/mfa", tag = "auth",
    responses(
        (status = 200, description = "Status", body = MfaStatusView),
        (status = 401, description = "Not signed in", body = platform_core::ErrorEnvelope)))]
pub async fn status(
    State(state): State<AppState>,
    AnySession(current): AnySession,
) -> Result<Json<MfaStatusView>, ApiError> {
    let auth = auth_state(&state)?;
    let s = auth.mfa.status(current.user.id).await?;
    Ok(Json(MfaStatusView {
        enrolled: s.enrolled,
        session_verified: current.mfa_verified,
        recovery_codes_left: s.recovery_codes_left,
    }))
}

/// Start setting up an authenticator app.
#[utoipa::path(post, path = "/api/v1/auth/mfa/enroll", tag = "auth",
    responses(
        (status = 200, description = "Add this to the app, then confirm a code", body = EnrollmentView),
        (status = 401, description = "Not signed in", body = platform_core::ErrorEnvelope),
        (status = 409, description = "Already set up", body = platform_core::ErrorEnvelope)))]
pub async fn enroll(
    State(state): State<AppState>,
    meta: ClientMeta,
    AnySession(current): AnySession,
) -> Result<Json<EnrollmentView>, ApiError> {
    let auth = auth_state(&state)?;
    // Authenticator apps show the site name (Admin Portal settings) as the issuer.
    let issuer = settings::site(&auth.pool)
        .await
        .map_or_else(|_| settings::DEFAULT_SITE_NAME.to_owned(), |s| s.name);
    let e = auth
        .mfa
        .start_enrollment(
            current.user.id,
            &current.user.email,
            &issuer,
            &meta.client_info(),
        )
        .await?;
    Ok(Json(EnrollmentView {
        secret: e.secret,
        otpauth_uri: e.otpauth_uri,
    }))
}

/// Finish setup with the first code from the app. Returns recovery codes.
#[utoipa::path(post, path = "/api/v1/auth/mfa/enroll/confirm", tag = "auth", request_body = CodeRequest,
    responses(
        (status = 200, description = "Set up; this session is verified", body = RecoveryCodesView),
        (status = 400, description = "Wrong code", body = platform_core::ErrorEnvelope),
        (status = 409, description = "Not started or already set up", body = platform_core::ErrorEnvelope),
        (status = 429, description = "Too many attempts", body = platform_core::ErrorEnvelope)))]
pub async fn confirm(
    State(state): State<AppState>,
    meta: ClientMeta,
    AnySession(current): AnySession,
    Json(body): Json<CodeRequest>,
) -> Result<Json<RecoveryCodesView>, ApiError> {
    limit_code_checks(&state, current.user.id, &meta).await?;
    let auth = auth_state(&state)?;
    let recovery_codes = auth
        .mfa
        .confirm_enrollment(
            current.user.id,
            current.session_id,
            &body.code,
            &meta.client_info(),
        )
        .await?;
    Ok(Json(RecoveryCodesView { recovery_codes }))
}

/// Verify this session with a code from the app or a recovery code.
#[utoipa::path(post, path = "/api/v1/auth/mfa/verify", tag = "auth", request_body = CodeRequest,
    responses(
        (status = 204, description = "This session is verified"),
        (status = 400, description = "Wrong, reused or expired code", body = platform_core::ErrorEnvelope),
        (status = 409, description = "Two-step verification isn't set up", body = platform_core::ErrorEnvelope),
        (status = 429, description = "Too many attempts", body = platform_core::ErrorEnvelope)))]
pub async fn verify(
    State(state): State<AppState>,
    meta: ClientMeta,
    AnySession(current): AnySession,
    Json(body): Json<CodeRequest>,
) -> Result<Response, ApiError> {
    limit_code_checks(&state, current.user.id, &meta).await?;
    let auth = auth_state(&state)?;
    auth.mfa
        .verify(
            current.user.id,
            current.session_id,
            &body.code,
            &meta.client_info(),
        )
        .await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Turn two-step verification off. Needs a verified session and a fresh code
/// from the app (or a recovery code).
#[utoipa::path(post, path = "/api/v1/auth/mfa/disable", tag = "auth", request_body = CodeRequest,
    responses(
        (status = 204, description = "Turned off"),
        (status = 400, description = "Wrong, reused or expired code", body = platform_core::ErrorEnvelope),
        (status = 403, description = "This session hasn't passed two-step verification", body = platform_core::ErrorEnvelope),
        (status = 409, description = "Two-step verification isn't set up", body = platform_core::ErrorEnvelope),
        (status = 429, description = "Too many attempts", body = platform_core::ErrorEnvelope)))]
pub async fn disable(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(current): RequireSession,
    Json(body): Json<CodeRequest>,
) -> Result<Response, ApiError> {
    limit_code_checks(&state, current.user.id, &meta).await?;
    let auth = auth_state(&state)?;
    auth.mfa
        .disable(
            current.user.id,
            current.session_id,
            &body.code,
            &meta.client_info(),
        )
        .await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
