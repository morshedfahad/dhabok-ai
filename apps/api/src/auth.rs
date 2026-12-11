//! HTTP-side authentication: cookies, origin checks, CSRF, client metadata,
//! rate limits and the session extractor (ADR-002, ADR-011).
//!
//! - The session token lives in an HttpOnly cookie; JavaScript can't read it.
//! - A separate CSRF token is readable by the web app and must be sent in the
//!   `X-CSRF-Token` header on every state-changing authenticated request.
//! - Every state-changing request must also come from an allowed `Origin`
//!   (this covers sign-in and sign-up, which have no session yet).

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{ConnectInfo, FromRequestParts, Request, State};
use axum::http::header::{COOKIE, SET_COOKIE, USER_AGENT};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, Method};
use axum::middleware::Next;
use axum::response::{IntoResponse as _, Response};
use identity::IdentityError;
use identity::accounts::Accounts;
use identity::session::{self, CurrentSession};
use infrastructure::ratelimit::RateLimiter;
use platform_core::ErrorCode;
use serde_json::json;
use sha2::{Digest as _, Sha256};
use sqlx::PgPool;

use crate::error::ApiError;
use crate::state::AppState;

pub const SESSION_COOKIE: &str = "dhabok_session";
pub const CSRF_COOKIE: &str = "dhabok_csrf";
pub const CSRF_HEADER: &str = "x-csrf-token";

/// Cookie attributes.
#[derive(Clone, Debug)]
pub struct CookieSettings {
    /// Adds `Secure`. Required in staging and production (HTTPS only).
    pub secure: bool,
}

/// Everything the auth endpoints need.
pub struct AuthState {
    pub accounts: Accounts,
    /// Runs as `dhabok_app` (customer side, row-level security).
    pub pool: PgPool,
    /// Runs as `dhabok_admin`; used only by `/api/v1/admin/*`.
    pub admin_pool: PgPool,
    /// Two-step verification.
    pub mfa: identity::mfa::Mfa,
    /// Seals secrets stored in the database (master key).
    pub secrets: infrastructure::crypto::SecretBox,
    /// The environment's SMTP settings (used while none are saved in the
    /// Admin Portal) and whether plain SMTP is allowed.
    pub email_policy: admin::settings::EmailPolicy,
    /// Calls AI providers (no redirects, bounded time).
    pub ai_http: ai::HttpClient,
    /// Where AI provider endpoints may point.
    pub ai_endpoints: ai::endpoint::EndpointPolicy,
    /// Google's addresses (sign-in, tokens, APIs); tests use a stand-in.
    pub google: ai::google::Endpoints,
    /// Where market prices come from.
    pub markets: markets::Endpoints,
    /// Meta's addresses (Graph API, consent dialog); tests use a stand-in.
    pub social: social::Endpoints,
    /// The browser worker (`None`: the browser tool is off).
    pub browser: Option<ai::browser::BrowserWorker>,
    pub limiter: Arc<dyn RateLimiter>,
    /// Calls payment providers (no redirects, bounded time).
    pub pay_http: payments::HttpClient,
    /// Where the payment providers are (fixed in production).
    pub pay_hosts: payments::Hosts,
    /// Tests only: Shopify is reached here and local store addresses are
    /// allowed (`None` in production).
    pub store_test_base: Option<String>,
    /// The site's public address, for the providers' return links.
    pub public_url: String,
    /// Object storage (uploaded documents).
    pub storage: Arc<dyn infrastructure::storage::ObjectStore>,
    pub cookies: CookieSettings,
    /// Origins allowed to make state-changing requests, e.g. `http://localhost:6080`.
    pub allowed_origins: Vec<String>,
    /// Read the client IP from `X-Forwarded-For`. Only behind a trusted proxy.
    pub trust_forwarded_for: bool,
}

impl AuthState {
    /// Builds a `Set-Cookie` header value.
    fn cookie(&self, name: &str, value: &str, max_age: Duration, http_only: bool) -> String {
        format!(
            "{name}={value}; Path=/; Max-Age={}; SameSite=Lax{}{}",
            max_age.as_secs(),
            if http_only { "; HttpOnly" } else { "" },
            if self.cookies.secure { "; Secure" } else { "" },
        )
    }

    /// Cookies for a new session.
    #[must_use]
    pub fn session_cookies(&self, issued: &session::IssuedSession) -> [String; 2] {
        [
            self.cookie(SESSION_COOKIE, &issued.token, issued.max_age, true),
            self.cookie(CSRF_COOKIE, &issued.csrf_token, issued.max_age, false),
        ]
    }

    /// A short-lived, HTTP-only cookie (for example, tying a Google sign-in
    /// to the browser that started it). An empty value with zero age clears it.
    #[must_use]
    pub fn short_cookie(&self, name: &str, value: &str, max_age: Duration) -> String {
        self.cookie(name, value, max_age, true)
    }

    /// Cookies that clear the session.
    #[must_use]
    pub fn clearing_cookies(&self) -> [String; 2] {
        [
            self.cookie(SESSION_COOKIE, "", Duration::ZERO, true),
            self.cookie(CSRF_COOKIE, "", Duration::ZERO, false),
        ]
    }
}

/// Adds `Set-Cookie` headers to a response.
pub fn with_cookies(mut response: Response, cookies: &[String]) -> Response {
    for cookie in cookies {
        if let Ok(value) = HeaderValue::from_str(cookie) {
            response.headers_mut().append(SET_COOKIE, value);
        }
    }
    response
}

/// Reads one cookie from the request headers.
#[must_use]
pub fn read_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_owned())
}

/// Returns the auth state, or 503 when the API runs without a database.
///
/// # Errors
/// `ServiceUnavailable` when auth isn't configured.
pub fn auth_state(state: &AppState) -> Result<&Arc<AuthState>, ApiError> {
    state
        .auth
        .as_ref()
        .ok_or(ApiError::new(ErrorCode::ServiceUnavailable))
}

// ---------- origin check (CSRF defence for every state-changing request) ----------

/// Rejects state-changing requests that don't come from an allowed origin.
/// Browsers always send `Origin` on such requests; a missing `Origin` is
/// accepted only with `Sec-Fetch-Site: same-origin`.
pub async fn require_allowed_origin(
    State(state): State<AppState>,
    req: Request,
    next: Next,
) -> Response {
    let safe = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    // Payment providers call back from their own sites, with no session;
    // those routes check every payment with the provider itself. Webhooks
    // check the sender's signature.
    if safe
        || req.uri().path().starts_with("/api/v1/payments/callbacks/")
        || req.uri().path().starts_with("/api/v1/webhooks/")
    {
        return next.run(req).await;
    }
    let Some(auth) = state.auth.as_ref() else {
        return next.run(req).await;
    };
    let headers = req.headers();
    let allowed = match headers.get("origin").and_then(|v| v.to_str().ok()) {
        Some(origin) => auth.allowed_origins.iter().any(|o| o == origin),
        None => headers
            .get("sec-fetch-site")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v == "same-origin"),
    };
    if allowed {
        next.run(req).await
    } else {
        tracing::warn!("request rejected: origin not allowed");
        ApiError::new(ErrorCode::Forbidden).into_response()
    }
}

// ---------- client metadata ----------

/// The caller's IP address and user agent, for rate limits and session records.
#[derive(Clone, Debug, Default)]
pub struct ClientMeta {
    pub ip: Option<IpAddr>,
    pub user_agent: Option<String>,
}

impl FromRequestParts<AppState> for ClientMeta {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let trust = state.auth.as_ref().is_some_and(|a| a.trust_forwarded_for);
        let forwarded = trust
            .then(|| {
                parts
                    .headers
                    .get("x-forwarded-for")
                    .and_then(|v| v.to_str().ok())
                    // The trusted proxy appends the address it saw: take the last entry.
                    .and_then(|v| v.rsplit(',').next())
                    .and_then(|v| v.trim().parse::<IpAddr>().ok())
            })
            .flatten();
        let peer = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(addr)| addr.ip());
        Ok(Self {
            ip: forwarded.or(peer),
            user_agent: parts
                .headers
                .get(USER_AGENT)
                .and_then(|v| v.to_str().ok())
                .map(|v| v.chars().take(512).collect()),
        })
    }
}

impl ClientMeta {
    /// Client details plus the current request ID, for security events.
    #[must_use]
    pub fn client_info(&self) -> identity::security::ClientInfo {
        identity::security::ClientInfo {
            ip: self.ip,
            user_agent: self.user_agent.clone(),
            request_id: crate::request_context::current_request_id().map(|id| id.to_string()),
        }
    }

    /// Request metadata for tenant audit records.
    #[must_use]
    pub fn request_meta(&self) -> tenancy::RequestMeta {
        tenancy::RequestMeta {
            request_id: crate::request_context::current_request_id().map(|id| id.to_string()),
            ip: self.ip,
        }
    }

    /// A stable rate-limit key for the caller's IP.
    #[must_use]
    pub fn ip_key(&self) -> String {
        self.ip
            .map_or_else(|| "unknown".to_owned(), |ip| ip.to_string())
    }
}

/// Hashes an identifier (an email) so rate-limit keys don't store it in clear.
#[must_use]
pub fn hashed_key(value: &str) -> String {
    let digest = Sha256::digest(value.trim().to_lowercase().as_bytes());
    digest.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

// ---------- rate limits ----------

/// One rate-limit rule: key, requests allowed, window.
pub struct Limit {
    pub key: String,
    pub max: u32,
    pub window: Duration,
}

/// Applies rules in order. Fails closed when the limiter is unavailable.
///
/// # Errors
/// `RateLimited` (with `Retry-After`) or `ServiceUnavailable`.
pub async fn enforce(auth: &AuthState, limits: &[Limit]) -> Result<(), ApiError> {
    for limit in limits {
        match auth.limiter.hit(&limit.key, limit.max, limit.window).await {
            Ok(decision) if decision.allowed => {}
            Ok(decision) => {
                tracing::warn!(rule = %limit.key.split(':').next().unwrap_or_default(), "rate limited");
                return Err(ApiError::new(ErrorCode::RateLimited)
                    .with_retry_after(decision.retry_after.as_secs().max(1)));
            }
            Err(_) => {
                tracing::error!("rate limiter unavailable; refusing auth request");
                return Err(ApiError::new(ErrorCode::ServiceUnavailable));
            }
        }
    }
    Ok(())
}

// ---------- session extractor ----------

/// A request with a valid session, whether or not it has passed two-step
/// verification yet. On state-changing methods it also requires a matching
/// `X-CSRF-Token` header. Only for signing out, reading the session and the
/// two-step endpoints themselves (and staff routes, which check two-step
/// on their own); everything else uses [`RequireSession`].
pub struct AnySession(pub CurrentSession);

impl FromRequestParts<AppState> for AnySession {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let auth = auth_state(state)?;
        let token = read_cookie(&parts.headers, SESSION_COOKIE)
            .ok_or(ApiError::new(ErrorCode::Unauthenticated))?;
        let current = session::authenticate(&auth.pool, &token, auth.accounts.config().sessions)
            .await
            .map_err(ApiError::from)?;
        let safe = matches!(parts.method, Method::GET | Method::HEAD | Method::OPTIONS);
        if !safe {
            let presented = parts
                .headers
                .get(CSRF_HEADER)
                .and_then(|v| v.to_str().ok())
                .unwrap_or_default();
            if !current.csrf_matches(presented) {
                tracing::warn!(session_id = %current.session_id, "CSRF token missing or wrong");
                return Err(ApiError::new(ErrorCode::Forbidden));
            }
        }
        Ok(Self(current))
    }
}

/// A request with a valid session that has passed two-step verification
/// when the account has it set up (`403 mfa_required` otherwise). On
/// state-changing methods it also requires a matching `X-CSRF-Token` header.
pub struct RequireSession(pub CurrentSession);

impl FromRequestParts<AppState> for RequireSession {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let AnySession(current) = AnySession::from_request_parts(parts, state).await?;
        if current.mfa_pending() {
            return Err(
                ApiError::new(ErrorCode::MfaRequired).with_details(json!({ "enrolled": true }))
            );
        }
        Ok(Self(current))
    }
}

// ---------- error mapping ----------

impl From<IdentityError> for ApiError {
    fn from(err: IdentityError) -> Self {
        match err {
            IdentityError::Validation(fields) => {
                let details = json!({
                    "fields": fields
                        .iter()
                        .map(|f| json!({ "field": f.field, "code": f.code }))
                        .collect::<Vec<_>>()
                });
                Self::new(ErrorCode::ValidationFailed).with_details(details)
            }
            IdentityError::InvalidCredentials => Self::new(ErrorCode::InvalidCredentials),
            IdentityError::EmailNotVerified => Self::new(ErrorCode::EmailNotVerified),
            IdentityError::InvalidToken => Self::new(ErrorCode::InvalidToken),
            IdentityError::Unauthenticated => Self::new(ErrorCode::Unauthenticated),
            IdentityError::InvalidMfaCode => Self::new(ErrorCode::InvalidMfaCode),
            IdentityError::SignUpClosed => Self::new(ErrorCode::SignUpClosed),
            IdentityError::MethodDisabled => Self::new(ErrorCode::Forbidden),
            IdentityError::MfaAlreadyEnrolled | IdentityError::MfaNotEnrolled => {
                Self::new(ErrorCode::Conflict)
            }
            IdentityError::Database(e) => Self::internal(&e),
            IdentityError::Hashing => {
                tracing::error!("password hashing failed");
                Self::new(ErrorCode::Internal)
            }
        }
    }
}
