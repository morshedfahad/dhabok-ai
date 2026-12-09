//! Signing in with Google.
//!
//! The site links to `/api/v1/auth/google/start`, which sends the browser to
//! Google. Google sends it back to `/api/v1/auth/google/callback`, which
//! signs the person in (creating or linking the account) and goes on to the
//! page they came from. The `state` carries the PKCE verifier, the nonce and
//! where to go next, sealed with the master key and good for 10 minutes; a
//! short-lived cookie ties it to the browser that started, so nobody can
//! sign someone else in to the wrong account.
//!
//! Uses the Google client staff entered in Admin → Tools, once "People may
//! sign in with Google" is switched on there.

use std::time::Duration;

use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse as _, Response};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use identity::accounts::GoogleSignIn;
use identity::error::IdentityError;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::auth::{AuthState, ClientMeta, Limit, auth_state, enforce, read_cookie, with_cookies};
use crate::error::ApiError;
use crate::routes::admin::db_error;
use crate::routes::connections::CallbackQuery;
use crate::state::AppState;

const STATE_CONTEXT: &str = "google_sign_in_state";
const STATE_SECONDS: i64 = 600;
const BIND_COOKIE: &str = "dhabok_google_sign_in";
const FALLBACK_NEXT: &str = "/orgs";

#[derive(Serialize, Deserialize)]
struct SignInState {
    /// PKCE verifier.
    v: String,
    /// Nonce sent to Google, checked in the ID token.
    n: String,
    /// Matches the browser's cookie.
    b: String,
    /// Where to go afterwards (a checked site path).
    x: String,
    /// Language for a new account.
    l: Option<String>,
    /// Expiry (Unix seconds).
    e: i64,
}

/// Where to go after signing in, and the language for a new account.
#[derive(Debug, Deserialize)]
pub struct StartQuery {
    #[serde(default)]
    pub next: Option<String>,
    #[serde(default)]
    pub locale: Option<String>,
}

/// A same-site path, like the site's `safeNext`; anything else becomes `/orgs`.
fn safe_next(raw: Option<&str>) -> String {
    match raw {
        Some(p)
            if p.len() <= 512
                && p.starts_with('/')
                && !p.starts_with("//")
                && !p.starts_with("/\\")
                && !p.chars().any(|c| c.is_control() || c == '\\') =>
        {
            p.to_owned()
        }
        _ => FALLBACK_NEXT.to_owned(),
    }
}

/// The invitation token when `next` is an invitation link.
fn invitation_token(next: &str) -> Option<String> {
    let query = next.strip_prefix("/invitations/accept?")?;
    url::form_urlencoded::parse(query.as_bytes())
        .find(|(k, _)| k == "token")
        .map(|(_, v)| v.into_owned())
        .filter(|t| !t.is_empty() && t.len() <= 200)
}

fn redirect_uri(auth: &AuthState) -> String {
    format!(
        "{}/api/v1/auth/google/callback",
        auth.public_url.trim_end_matches('/')
    )
}

fn go(to: String) -> Response {
    (StatusCode::SEE_OTHER, [(header::LOCATION, to)]).into_response()
}

/// Back to the sign-in page with `?google=<outcome>`.
fn back(auth: &AuthState, outcome: &str, next: &str) -> Response {
    let base = auth.public_url.trim_end_matches('/');
    let next: String = url::form_urlencoded::byte_serialize(next.as_bytes()).collect();
    let res = go(format!("{base}/sign-in?google={outcome}&next={next}"));
    with_cookies(res, &[auth.short_cookie(BIND_COOKIE, "", Duration::ZERO)])
}

async fn client(auth: &AuthState) -> Result<Option<(String, String)>, ApiError> {
    let mut conn = auth.admin_pool.acquire().await.map_err(db_error)?;
    Ok(admin::google::sign_in_client(&mut conn, &auth.secrets).await?)
}

/// Whether people may sign in with Google (for the site's sign-in page).
///
/// # Errors
/// Database errors.
pub async fn available(auth: &AuthState) -> Result<bool, ApiError> {
    Ok(client(auth).await?.is_some())
}

/// Start signing in with Google: sends the browser to Google. Goes back to
/// the sign-in page with `?google=unavailable` when it is switched off.
#[utoipa::path(get, path = "/api/v1/auth/google/start", tag = "auth",
    params(("next" = Option<String>, Query, description = "Site path to go to afterwards"),
           ("locale" = Option<String>, Query, description = "Language for a new account")),
    responses((status = 303, description = "On to Google, or back to sign-in"),
              (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn start(
    State(state): State<AppState>,
    meta: ClientMeta,
    Query(q): Query<StartQuery>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[Limit {
            key: format!("google-signin-ip:{}", meta.ip_key()),
            max: 30,
            window: Duration::from_secs(3600),
        }],
    )
    .await?;
    let next = safe_next(q.next.as_deref());
    let Some((client_id, _)) = client(auth).await? else {
        return Ok(back(auth, "unavailable", &next));
    };
    let (verifier, challenge) = ai::google::pkce();
    let nonce = ai::google::random();
    let bind = ai::google::random();
    let locale = q
        .locale
        .filter(|l| l.len() <= 10 && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
    let st = SignInState {
        v: verifier,
        n: nonce.clone(),
        b: bind.clone(),
        x: next,
        l: locale,
        e: OffsetDateTime::now_utc().unix_timestamp() + STATE_SECONDS,
    };
    let payload = serde_json::to_vec(&st).map_err(|e| ApiError::internal(&e))?;
    let sealed = auth
        .secrets
        .seal(&payload, STATE_CONTEXT)
        .map_err(|e| ApiError::internal(&e))?;
    let url = ai::google::sign_in_url(
        &auth.google,
        &client_id,
        &redirect_uri(auth),
        &URL_SAFE_NO_PAD.encode(sealed),
        &challenge,
        &nonce,
    );
    let max_age = Duration::from_secs(STATE_SECONDS.unsigned_abs());
    Ok(with_cookies(
        go(url),
        &[auth.short_cookie(BIND_COOKIE, &bind, max_age)],
    ))
}

fn open_state(auth: &AuthState, raw: &str) -> Option<SignInState> {
    let bytes = URL_SAFE_NO_PAD.decode(raw).ok()?;
    let opened = auth.secrets.open(&bytes, STATE_CONTEXT).ok()?;
    let st: SignInState = serde_json::from_slice(&opened).ok()?;
    (st.e >= OffsetDateTime::now_utc().unix_timestamp()).then_some(st)
}

/// Google sends the browser back here. Signs the person in and goes on to
/// where they started; otherwise back to the sign-in page with
/// `?google=denied`, `closed` (invitation-only and no account),
/// `unavailable` or `failed`.
#[utoipa::path(get, path = "/api/v1/auth/google/callback", tag = "auth",
    params(("code" = Option<String>, Query), ("state" = Option<String>, Query), ("error" = Option<String>, Query)),
    responses((status = 303, description = "Signed in and on to the site, or back to sign-in"),
              (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn callback(
    State(state): State<AppState>,
    meta: ClientMeta,
    headers: HeaderMap,
    Query(q): Query<CallbackQuery>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[Limit {
            key: format!("google-signin-cb-ip:{}", meta.ip_key()),
            max: 30,
            window: Duration::from_secs(300),
        }],
    )
    .await?;
    let Some(st) = q.state.as_deref().and_then(|raw| open_state(auth, raw)) else {
        return Ok(back(auth, "failed", FALLBACK_NEXT));
    };
    // Only the browser that started may finish.
    if read_cookie(&headers, BIND_COOKIE).as_deref() != Some(st.b.as_str()) {
        return Ok(back(auth, "failed", &st.x));
    }
    if q.error.is_some() {
        return Ok(back(auth, "denied", &st.x));
    }
    let Some(code) = q
        .code
        .as_deref()
        .filter(|c| !c.is_empty() && c.len() <= 2000)
    else {
        return Ok(back(auth, "failed", &st.x));
    };
    let Some((client_id, secret)) = client(auth).await? else {
        return Ok(back(auth, "unavailable", &st.x));
    };
    let tokens = match ai::google::exchange(
        &auth.ai_http,
        &auth.google,
        (&client_id, &secret),
        code,
        &redirect_uri(auth),
        &st.v,
    )
    .await
    {
        Ok(t) => t,
        Err(e) => {
            tracing::warn!(error = %e, "Google sign-in code exchange failed");
            return Ok(back(auth, "failed", &st.x));
        }
    };
    let Some(profile) = tokens
        .id_token
        .as_deref()
        .and_then(|t| ai::google::profile_from_id_token(t, &client_id, &st.n))
    else {
        tracing::warn!("Google sign-in answered without a usable ID token");
        return Ok(back(auth, "failed", &st.x));
    };
    let result = auth
        .accounts
        .sign_in_google(
            GoogleSignIn {
                subject: profile.subject,
                email: profile.email,
                name: profile.name,
                locale: st.l.clone(),
                invitation_token: invitation_token(&st.x),
            },
            &meta.client_info(),
        )
        .await;
    let issued = match result {
        Ok((issued, _)) => issued,
        Err(IdentityError::SignUpClosed) => return Ok(back(auth, "closed", &st.x)),
        Err(IdentityError::InvalidCredentials) => return Ok(back(auth, "failed", &st.x)),
        Err(e) => return Err(e.into()),
    };
    let base = auth.public_url.trim_end_matches('/');
    let [session, csrf] = auth.session_cookies(&issued);
    Ok(with_cookies(
        go(format!("{base}{}", st.x)),
        &[
            session,
            csrf,
            auth.short_cookie(BIND_COOKIE, "", Duration::ZERO),
        ],
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_paths_stay_on_the_site() {
        assert_eq!(safe_next(Some("/orgs/1")), "/orgs/1");
        assert_eq!(safe_next(Some("//evil.test")), FALLBACK_NEXT);
        assert_eq!(safe_next(Some("https://evil.test")), FALLBACK_NEXT);
        assert_eq!(safe_next(Some("/\\evil.test")), FALLBACK_NEXT);
        assert_eq!(safe_next(Some("/a\nb")), FALLBACK_NEXT);
        assert_eq!(safe_next(None), FALLBACK_NEXT);
    }

    #[test]
    fn invitation_tokens_come_from_invitation_links() {
        assert_eq!(
            invitation_token("/invitations/accept?token=abc").as_deref(),
            Some("abc")
        );
        assert_eq!(invitation_token("/orgs?token=abc"), None);
        assert_eq!(invitation_token("/invitations/accept?x=1"), None);
    }
}
