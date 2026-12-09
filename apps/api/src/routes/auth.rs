//! Authentication endpoints under `/api/v1/auth`.
//!
//! Responses for sign-up, resend and forgot-password are identical whether or
//! not the account exists (threat AUTH-2). Every endpoint is rate-limited per
//! IP, and per email where an email is submitted (threat AUTH-1).

use std::time::Duration;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse as _, Response};
use identity::accounts::SignUp;
use identity::session::{CurrentUser, IssuedSession};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::auth::{
    AnySession, AuthState, ClientMeta, Limit, auth_state, enforce, hashed_key, with_cookies,
};
use crate::error::ApiError;
use crate::state::AppState;

const MINUTE: Duration = Duration::from_secs(60);
const HOUR: Duration = Duration::from_secs(3600);

/// The signed-in user.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct UserView {
    #[schema(value_type = String, format = Uuid)]
    pub id: uuid::Uuid,
    pub email: String,
    pub display_name: String,
    /// `en` or `bn-BD`.
    pub locale: String,
    pub email_verified: bool,
}

impl From<CurrentUser> for UserView {
    fn from(u: CurrentUser) -> Self {
        Self {
            id: u.id,
            email: u.email,
            display_name: u.display_name,
            locale: u.locale,
            email_verified: u.email_verified,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Accepted {
    /// Always `accepted`. The outcome is sent by email.
    pub status: String,
}

fn accepted() -> Response {
    (
        StatusCode::ACCEPTED,
        Json(Accepted {
            status: "accepted".to_owned(),
        }),
    )
        .into_response()
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SignUpRequest {
    pub email: String,
    pub password: String,
    pub display_name: String,
    /// A language that is turned on, like `en` or `bn-BD`. Defaults to the
    /// site's default language.
    #[serde(default)]
    pub locale: Option<String>,
    /// The token from the invitation link the person followed. Required when
    /// sign-up is invitation-only (otherwise 403 `sign_up_closed`).
    #[serde(default)]
    pub invitation_token: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct EmailRequest {
    pub email: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct TokenRequest {
    pub token: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SignInRequest {
    pub email: String,
    pub password: String,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct ResetPasswordRequest {
    pub token: String,
    pub new_password: String,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SessionView {
    pub user: UserView,
    /// The CSRF token to send as `X-CSRF-Token` on state-changing requests.
    /// Also set as the readable `dhabok_csrf` cookie. Only returned at sign-in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub csrf_token: Option<String>,
    pub mfa_verified: bool,
    /// The account has two-step verification set up and this session hasn't
    /// passed it: send the person to enter a code before anything else.
    pub mfa_required: bool,
}

/// Create an account. A verification email follows.
#[utoipa::path(post, path = "/api/v1/auth/sign-up", tag = "auth", request_body = SignUpRequest,
    responses(
        (status = 202, description = "Accepted; check your email", body = Accepted),
        (status = 403, description = "Sign-up is invitation-only and no valid invitation was given (`sign_up_closed`)", body = platform_core::ErrorEnvelope),
        (status = 422, description = "Invalid fields", body = platform_core::ErrorEnvelope),
        (status = 429, description = "Too many attempts", body = platform_core::ErrorEnvelope)))]
pub async fn sign_up(
    State(state): State<AppState>,
    meta: ClientMeta,
    Json(body): Json<SignUpRequest>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[
            Limit {
                key: format!("signup-ip:{}", meta.ip_key()),
                max: 10,
                window: HOUR,
            },
            Limit {
                key: format!("signup-email:{}", hashed_key(&body.email)),
                max: 3,
                window: HOUR,
            },
        ],
    )
    .await?;
    auth.accounts
        .sign_up(SignUp {
            email: body.email,
            password: body.password,
            display_name: body.display_name,
            locale: body.locale,
            invitation_token: body.invitation_token,
        })
        .await?;
    Ok(accepted())
}

/// Confirm an email address with the token from the verification email.
#[utoipa::path(post, path = "/api/v1/auth/verify-email", tag = "auth", request_body = TokenRequest,
    responses(
        (status = 200, description = "Email verified", body = UserView),
        (status = 400, description = "Invalid or expired link", body = platform_core::ErrorEnvelope)))]
pub async fn verify_email(
    State(state): State<AppState>,
    meta: ClientMeta,
    Json(body): Json<TokenRequest>,
) -> Result<Json<UserView>, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[Limit {
            key: format!("token-ip:{}", meta.ip_key()),
            max: 30,
            window: HOUR,
        }],
    )
    .await?;
    let user = auth
        .accounts
        .verify_email(&body.token, &meta.client_info())
        .await?;
    Ok(Json(user.into()))
}

/// Send a new verification email (if the account exists and isn't verified).
#[utoipa::path(post, path = "/api/v1/auth/verify-email/resend", tag = "auth", request_body = EmailRequest,
    responses((status = 202, description = "Accepted", body = Accepted)))]
pub async fn resend_verification(
    State(state): State<AppState>,
    meta: ClientMeta,
    Json(body): Json<EmailRequest>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[
            Limit {
                key: format!("mail-ip:{}", meta.ip_key()),
                max: 10,
                window: HOUR,
            },
            Limit {
                key: format!("mail-email:{}", hashed_key(&body.email)),
                max: 3,
                window: HOUR,
            },
        ],
    )
    .await?;
    auth.accounts.resend_verification(&body.email).await?;
    Ok(accepted())
}

/// Sign in. Sets the session and CSRF cookies.
#[utoipa::path(post, path = "/api/v1/auth/sign-in", tag = "auth", request_body = SignInRequest,
    responses(
        (status = 200, description = "Signed in", body = SessionView),
        (status = 401, description = "Wrong email or password", body = platform_core::ErrorEnvelope),
        (status = 403, description = "Email not verified", body = platform_core::ErrorEnvelope),
        (status = 429, description = "Too many attempts", body = platform_core::ErrorEnvelope)))]
pub async fn sign_in(
    State(state): State<AppState>,
    meta: ClientMeta,
    Json(body): Json<SignInRequest>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[
            Limit {
                key: format!("signin-ip:{}", meta.ip_key()),
                max: 20,
                window: 5 * MINUTE,
            },
            Limit {
                key: format!("signin-email:{}", hashed_key(&body.email)),
                max: 10,
                window: 15 * MINUTE,
            },
        ],
    )
    .await?;
    let (issued, user) = auth
        .accounts
        .sign_in(&body.email, body.password, &meta.client_info())
        .await?;
    signed_in(auth, issued, user).await
}

/// The answer to a successful sign-in: the session cookies and who it is.
async fn signed_in(
    auth: &AuthState,
    issued: IssuedSession,
    user: CurrentUser,
) -> Result<Response, ApiError> {
    let cookies = auth.session_cookies(&issued);
    let mfa_required = auth.mfa.status(user.id).await?.enrolled;
    let body = SessionView {
        user: user.into(),
        csrf_token: Some(issued.csrf_token),
        mfa_verified: false,
        mfa_required,
    };
    Ok(with_cookies(Json(body).into_response(), &cookies))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct EmailCodeRequest {
    pub email: String,
    /// A language that is turned on, for the email and a new account.
    #[serde(default)]
    pub locale: Option<String>,
    /// The token from the invitation link the person followed, if any.
    #[serde(default)]
    pub invitation_token: Option<String>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct EmailCodeSignInRequest {
    pub email: String,
    /// The 6 digits from the email.
    pub code: String,
}

/// Email a one-time sign-in code. The answer is the same whether or not the
/// address has an account; someone without one gets a code only when
/// sign-up allows them. `403` when signing in with a code is switched off.
#[utoipa::path(post, path = "/api/v1/auth/email-code", tag = "auth", request_body = EmailCodeRequest,
    responses(
        (status = 202, description = "Accepted; check your email", body = Accepted),
        (status = 403, description = "Signing in with a code is switched off", body = platform_core::ErrorEnvelope),
        (status = 422, description = "Invalid email", body = platform_core::ErrorEnvelope),
        (status = 429, description = "Too many requests", body = platform_core::ErrorEnvelope)))]
pub async fn send_email_code(
    State(state): State<AppState>,
    meta: ClientMeta,
    Json(body): Json<EmailCodeRequest>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[
            Limit {
                key: format!("code-mail-ip:{}", meta.ip_key()),
                max: 10,
                window: HOUR,
            },
            Limit {
                key: format!("code-mail-email:{}", hashed_key(&body.email)),
                max: 5,
                window: HOUR,
            },
        ],
    )
    .await?;
    auth.accounts
        .send_sign_in_code(identity::accounts::EmailCodeRequest {
            email: body.email,
            locale: body.locale,
            invitation_token: body.invitation_token,
        })
        .await?;
    Ok(accepted())
}

/// Sign in with the code from the email. Sets the session and CSRF cookies.
/// A code works once, for 10 minutes; five wrong tries spend it.
#[utoipa::path(post, path = "/api/v1/auth/email-code/sign-in", tag = "auth", request_body = EmailCodeSignInRequest,
    responses(
        (status = 200, description = "Signed in", body = SessionView),
        (status = 401, description = "Wrong, used or expired code", body = platform_core::ErrorEnvelope),
        (status = 403, description = "Signing in with a code is switched off", body = platform_core::ErrorEnvelope),
        (status = 429, description = "Too many attempts", body = platform_core::ErrorEnvelope)))]
pub async fn sign_in_with_email_code(
    State(state): State<AppState>,
    meta: ClientMeta,
    Json(body): Json<EmailCodeSignInRequest>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[
            Limit {
                key: format!("code-ip:{}", meta.ip_key()),
                max: 20,
                window: 5 * MINUTE,
            },
            Limit {
                key: format!("code-email:{}", hashed_key(&body.email)),
                max: 10,
                window: 15 * MINUTE,
            },
        ],
    )
    .await?;
    let (issued, user) = auth
        .accounts
        .sign_in_with_code(&body.email, &body.code, &meta.client_info())
        .await?;
    signed_in(auth, issued, user).await
}

/// Sign out the current session. Requires the CSRF header.
#[utoipa::path(post, path = "/api/v1/auth/sign-out", tag = "auth",
    responses(
        (status = 204, description = "Signed out"),
        (status = 401, description = "Not signed in", body = platform_core::ErrorEnvelope),
        (status = 403, description = "Missing or wrong CSRF token", body = platform_core::ErrorEnvelope)))]
pub async fn sign_out(
    State(state): State<AppState>,
    meta: ClientMeta,
    AnySession(current): AnySession,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    auth.accounts
        .sign_out(current.session_id, current.user.id, &meta.client_info())
        .await?;
    Ok(with_cookies(
        StatusCode::NO_CONTENT.into_response(),
        &auth.clearing_cookies(),
    ))
}

/// The current session's user.
#[utoipa::path(get, path = "/api/v1/auth/session", tag = "auth",
    responses(
        (status = 200, description = "Signed in", body = SessionView),
        (status = 401, description = "Not signed in", body = platform_core::ErrorEnvelope)))]
pub async fn current_session(AnySession(current): AnySession) -> Json<SessionView> {
    let mfa_required = current.mfa_pending();
    Json(SessionView {
        user: current.user.into(),
        csrf_token: None,
        mfa_verified: current.mfa_verified,
        mfa_required,
    })
}

/// Email a password-reset link (if the account exists).
#[utoipa::path(post, path = "/api/v1/auth/password/forgot", tag = "auth", request_body = EmailRequest,
    responses((status = 202, description = "Accepted", body = Accepted)))]
pub async fn forgot_password(
    State(state): State<AppState>,
    meta: ClientMeta,
    Json(body): Json<EmailRequest>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[
            Limit {
                key: format!("mail-ip:{}", meta.ip_key()),
                max: 10,
                window: HOUR,
            },
            Limit {
                key: format!("mail-email:{}", hashed_key(&body.email)),
                max: 3,
                window: HOUR,
            },
        ],
    )
    .await?;
    auth.accounts.forgot_password(&body.email).await?;
    Ok(accepted())
}

/// Set a new password with the token from the reset email. Signs out every session.
#[utoipa::path(post, path = "/api/v1/auth/password/reset", tag = "auth", request_body = ResetPasswordRequest,
    responses(
        (status = 200, description = "Password changed", body = Accepted),
        (status = 400, description = "Invalid or expired link", body = platform_core::ErrorEnvelope),
        (status = 422, description = "Weak password", body = platform_core::ErrorEnvelope)))]
pub async fn reset_password(
    State(state): State<AppState>,
    meta: ClientMeta,
    Json(body): Json<ResetPasswordRequest>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[Limit {
            key: format!("token-ip:{}", meta.ip_key()),
            max: 30,
            window: HOUR,
        }],
    )
    .await?;
    auth.accounts
        .reset_password(&body.token, body.new_password, &meta.client_info())
        .await?;
    let response = Json(Accepted {
        status: "password_reset".to_owned(),
    })
    .into_response();
    Ok(with_cookies(response, &auth.clearing_cookies()))
}
