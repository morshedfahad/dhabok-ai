//! Connecting an organization's Google account (roadmap step 8, part B).
//!
//! An owner starts from the site; Google asks for consent and sends the
//! browser back to `/api/v1/connections/google/callback`, which stores the
//! tokens sealed and returns to the site's Connections page. The `state`
//! carries who started it, for which organization, and the PKCE verifier,
//! sealed with the master key and good for 10 minutes.

use std::time::Duration;

use admin::google::{GoogleClientInput, GoogleClientView};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse as _, Response};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tenancy::connections::{self, GoogleConnectionView, NewGoogle};
use tenancy::error::TenancyError;
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::{AuthState, ClientMeta, Limit, RequireSession, auth_state, enforce};
use crate::error::ApiError;
use crate::routes::admin::{DENIED, Staff, db_error, request_meta};
use crate::state::AppState;
use crate::tool_loop::google_context;

const STATE_CONTEXT: &str = "google_oauth_state";
const STATE_SECONDS: i64 = 600;

/// An organization's connections.
#[derive(Debug, Serialize, ToSchema)]
pub struct ConnectionsPage {
    /// The caller may connect and disconnect.
    pub can_manage: bool,
    pub google: Option<GoogleConnectionView>,
    /// The platform has Google set up, so connecting is possible.
    pub google_available: bool,
}

/// Where to send the person to connect.
#[derive(Debug, Serialize, ToSchema)]
pub struct ConnectStart {
    pub url: String,
}

/// The Google client, with the address to register at Google.
#[derive(Debug, Serialize, ToSchema)]
pub struct GoogleClientPage {
    #[serde(flatten)]
    pub client: GoogleClientView,
    /// The redirect URI to add to the OAuth client at Google.
    pub redirect_uri: String,
    /// The second redirect URI to add, for signing in with Google.
    pub sign_in_redirect_uri: String,
}

#[derive(Serialize, Deserialize)]
struct OauthState {
    t: Uuid,
    u: Uuid,
    v: String,
    e: i64,
}

fn redirect_uri(auth: &AuthState) -> String {
    format!(
        "{}/api/v1/connections/google/callback",
        auth.public_url.trim_end_matches('/')
    )
}

fn sign_in_redirect_uri(auth: &AuthState) -> String {
    format!(
        "{}/api/v1/auth/google/callback",
        auth.public_url.trim_end_matches('/')
    )
}

async fn google_client(auth: &AuthState) -> Result<Option<(String, String)>, ApiError> {
    let mut conn = auth.admin_pool.acquire().await.map_err(db_error)?;
    Ok(admin::google::runtime_client(&mut conn, &auth.secrets).await?)
}

/// The organization's connected accounts. Any member; needs the tools module.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/connections", tag = "tools",
    params(("tenant_id" = Uuid, Path)),
    responses((status = 200, body = ConnectionsPage), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn list(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
) -> Result<Json<ConnectionsPage>, ApiError> {
    let auth = auth_state(&state)?;
    let view = connections::view(&auth.pool, s.user.id, tenant_id).await?;
    Ok(Json(ConnectionsPage {
        can_manage: view.can_manage,
        google: view.google,
        google_available: google_client(auth).await?.is_some(),
    }))
}

/// Start connecting a Google account: returns Google's consent address.
/// Needs `connection.manage`; `409 google_not_configured` until staff set
/// Google up.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/connections/google", tag = "tools",
    params(("tenant_id" = Uuid, Path)),
    responses((status = 200, body = ConnectStart), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 409, body = platform_core::ErrorEnvelope),
              (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn start(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
) -> Result<Json<ConnectStart>, ApiError> {
    let auth = auth_state(&state)?;
    let actor = s.user.id;
    enforce(
        auth,
        &[Limit {
            key: format!("google-connect:{actor}"),
            max: 20,
            window: Duration::from_secs(3600),
        }],
    )
    .await?;
    connections::require_manage(&auth.pool, actor, tenant_id).await?;
    let (client_id, _) = google_client(auth)
        .await?
        .ok_or(TenancyError::Conflict("google_not_configured"))?;
    let (verifier, challenge) = ai::google::pkce();
    let payload = json!(OauthState {
        t: tenant_id,
        u: actor,
        v: verifier,
        e: OffsetDateTime::now_utc().unix_timestamp() + STATE_SECONDS,
    })
    .to_string();
    let sealed = auth
        .secrets
        .seal(payload.as_bytes(), STATE_CONTEXT)
        .map_err(|e| ApiError::internal(&e))?;
    let url = ai::google::auth_url(
        &auth.google,
        &client_id,
        &redirect_uri(auth),
        &URL_SAFE_NO_PAD.encode(sealed),
        &challenge,
    );
    Ok(Json(ConnectStart { url }))
}

/// What Google sends back.
#[derive(Debug, Deserialize)]
pub struct CallbackQuery {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

fn open_state(auth: &AuthState, raw: &str) -> Option<OauthState> {
    let bytes = URL_SAFE_NO_PAD.decode(raw).ok()?;
    let opened = auth.secrets.open(&bytes, STATE_CONTEXT).ok()?;
    let st: OauthState = serde_json::from_slice(&opened).ok()?;
    (st.e >= OffsetDateTime::now_utc().unix_timestamp()).then_some(st)
}

fn back(auth: &AuthState, tenant_id: Option<Uuid>, outcome: &str) -> Response {
    let base = auth.public_url.trim_end_matches('/');
    let to = match tenant_id {
        Some(t) => format!("{base}/orgs/{t}/connections?google={outcome}"),
        None => format!("{base}/orgs"),
    };
    (StatusCode::SEE_OTHER, [(header::LOCATION, to)]).into_response()
}

/// Google sends the browser back here after consent. Stores the connection
/// and goes on to the site's Connections page with `?google=connected`,
/// `denied` or `failed`.
#[utoipa::path(get, path = "/api/v1/connections/google/callback", tag = "tools",
    params(("code" = Option<String>, Query), ("state" = Option<String>, Query), ("error" = Option<String>, Query)),
    responses((status = 303, description = "On to the Connections page")))]
pub async fn callback(
    State(state): State<AppState>,
    meta: ClientMeta,
    session: Result<RequireSession, ApiError>,
    Query(q): Query<CallbackQuery>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let Some(st) = q.state.as_deref().and_then(|raw| open_state(auth, raw)) else {
        return Ok(back(auth, None, "failed"));
    };
    // Only the person who started it may finish it.
    let Ok(RequireSession(s)) = session else {
        return Ok(back(auth, Some(st.t), "failed"));
    };
    if s.user.id != st.u {
        return Ok(back(auth, Some(st.t), "failed"));
    }
    if q.error.is_some() {
        return Ok(back(auth, Some(st.t), "denied"));
    }
    let Some(code) = q
        .code
        .as_deref()
        .filter(|c| !c.is_empty() && c.len() <= 2000)
    else {
        return Ok(back(auth, Some(st.t), "failed"));
    };
    let Some(client) = google_client(auth).await? else {
        return Ok(back(auth, Some(st.t), "failed"));
    };
    let tokens = match ai::google::exchange(
        &auth.ai_http,
        &auth.google,
        (&client.0, &client.1),
        code,
        &redirect_uri(auth),
        &st.v,
    )
    .await
    {
        Ok(t) => t,
        Err(e) => {
            tracing::warn!(error = %e, "Google code exchange failed");
            return Ok(back(auth, Some(st.t), "failed"));
        }
    };
    let email = tokens
        .id_token
        .as_deref()
        .and_then(ai::google::email_from_id_token);
    let (Some(email), Some(refresh)) = (email, tokens.refresh_token.as_deref()) else {
        tracing::warn!("Google answered without an email or a refresh token");
        return Ok(back(auth, Some(st.t), "failed"));
    };
    let seal = |kind: &str, value: &str| {
        auth.secrets
            .seal(value.as_bytes(), &google_context(kind, st.t))
            .map_err(|e| ApiError::internal(&e))
    };
    let refresh_sealed = seal("refresh", refresh)?;
    let access_sealed = seal("access", &tokens.access_token)?;
    let expires = OffsetDateTime::now_utc()
        + time::Duration::seconds(i64::try_from(tokens.expires_in).unwrap_or(3600));
    connections::save_google(
        &auth.pool,
        st.u,
        st.t,
        &NewGoogle {
            google_email: &email,
            scopes: tokens.scope.as_deref().unwrap_or(ai::google::SCOPES),
            refresh: &refresh_sealed,
            access: &access_sealed,
            access_expires_at: expires,
        },
        &meta.request_meta(),
    )
    .await?;
    Ok(back(auth, Some(st.t), "connected"))
}

/// Disconnect the Google account (and ask Google to forget the token).
/// Needs `connection.manage`.
#[utoipa::path(delete, path = "/api/v1/tenants/{tenant_id}/connections/google", tag = "tools",
    params(("tenant_id" = Uuid, Path)),
    responses((status = 204, description = "Disconnected"), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn disconnect(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
) -> Result<StatusCode, ApiError> {
    let auth = auth_state(&state)?;
    let sealed =
        connections::remove_google(&auth.pool, s.user.id, tenant_id, &meta.request_meta()).await?;
    if let Some(token) = auth
        .secrets
        .open(&sealed, &google_context("refresh", tenant_id))
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
    {
        ai::google::revoke(&auth.ai_http, &auth.google, &token).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// The Google client and the redirect URI to register. Needs `admin.ai.read`.
#[utoipa::path(get, path = "/api/v1/admin/connectors/google", tag = "tools",
    responses((status = 200, body = GoogleClientPage), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn admin_get(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<GoogleClientPage>, ApiError> {
    let auth = auth_state(&state)?;
    let mut conn = auth.admin_pool.acquire().await.map_err(db_error)?;
    Ok(Json(GoogleClientPage {
        client: admin::google::get(&mut conn, &staff.access).await?,
        redirect_uri: redirect_uri(auth),
        sign_in_redirect_uri: sign_in_redirect_uri(auth),
    }))
}

/// Save the Google client (the secret is needed the first time). Needs
/// `admin.ai.manage`.
#[utoipa::path(put, path = "/api/v1/admin/connectors/google", tag = "tools", request_body = GoogleClientInput,
    responses((status = 200, body = GoogleClientPage), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 422, body = platform_core::ErrorEnvelope)))]
pub async fn admin_update(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Json(body): Json<GoogleClientInput>,
) -> Result<Json<GoogleClientPage>, ApiError> {
    let auth = auth_state(&state)?;
    let mut tx = auth.admin_pool.begin().await.map_err(db_error)?;
    let client = admin::google::update(
        &mut tx,
        &staff.access,
        &auth.secrets,
        &body,
        &request_meta(&meta),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(GoogleClientPage {
        client,
        redirect_uri: redirect_uri(auth),
        sign_in_redirect_uri: sign_in_redirect_uri(auth),
    }))
}
