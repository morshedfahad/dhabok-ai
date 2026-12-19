//! Kotha ko (কথা কও): each member's voice assistant. See [`crate::kotha`].
//!
//! - `GET …/kotha-ko` says what is set up and which models may be picked.
//! - `POST …/kotha-ko/messages` takes the conversation (kept by the page)
//!   and returns the reply and anything Kotha ko did.

use std::time::Duration;

use axum::Json;
use axum::extract::{Path, State};
use platform_core::ErrorCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tenancy::error::TenancyError;
use tenancy::kotha::KothaModels;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::{AuthState, ClientMeta, Limit, RequireSession, auth_state, enforce};
use crate::error::ApiError;
use crate::kotha::{self, Asker, KothaReply, KothaTurn};
use crate::state::AppState;

/// Largest message, in bytes (a photo and the conversation).
pub const BODY_MAX: usize = 1024 * 1024;

/// What Kotha ko can do for this person.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct KothaStatus {
    /// Models the person may pick, default first.
    pub models: KothaModels,
    /// Speaking to it works.
    pub listen: bool,
    /// Its answers can be read aloud.
    pub speak: bool,
    /// It can draw pictures.
    pub pictures: bool,
    /// Live, hands-free conversation works.
    pub live: bool,
    /// Longest live conversation, in seconds.
    pub live_max_seconds: u64,
    /// It can start goals for the person.
    pub can_start_goals: bool,
    /// Markets it can look up.
    pub markets: Vec<String>,
    /// Longest recording, in seconds.
    pub max_seconds: u32,
}

/// A message to Kotha ko.
#[derive(Debug, Deserialize, ToSchema)]
pub struct KothaInput {
    /// The conversation so far, oldest first; the last turn is the person's
    /// (`role` `user`). At most the last 20 are used.
    pub messages: Vec<KothaTurn>,
    /// A photo for it to look at: a JPEG, PNG or WebP `data:` URL.
    #[serde(default)]
    pub photo: Option<String>,
    /// `bn`, `en` or `auto` (default: the person's language).
    #[serde(default)]
    pub language: Option<String>,
    /// The chat model; omit for the default.
    #[serde(default)]
    pub model_id: Option<Uuid>,
    /// The picture model; omit for the default.
    #[serde(default)]
    pub picture_model_id: Option<Uuid>,
}

pub(crate) struct Situation {
    pub org_name: String,
    pub goal_workspace: Option<Uuid>,
    pub workspaces: Vec<Uuid>,
    pub markets: Vec<String>,
    pub social: Vec<crate::kotha::SocialTarget>,
    /// A dropshipping supplier is connected and the person manages the
    /// shop.
    pub dropship: bool,
}

pub(crate) async fn situation(
    auth: &AuthState,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<Situation, ApiError> {
    let org = tenancy::tenants::get(&auth.pool, actor, tenant_id).await?;
    let all = tenancy::workspaces::list(&auth.pool, actor, tenant_id).await?;
    let main = all.iter().find(|w| w.is_default).or_else(|| all.first());
    let goal_workspace = match main {
        Some(w) => tenancy::objectives::list(&auth.pool, actor, tenant_id, w.id)
            .await
            .ok()
            .filter(|l| l.can_run)
            .map(|_| w.id),
        None => None,
    };
    let markets = tenancy::markets::list_markets(&auth.pool, actor, tenant_id)
        .await
        .map(|m| m.into_iter().map(|m| m.market).collect())
        .unwrap_or_default();
    // Accounts Kotha ko may draft posts for (the person may write posts).
    let social = match tenancy::social::overview(&auth.pool, actor, tenant_id).await {
        Ok(o) if o.rights.post => o
            .accounts
            .into_iter()
            .filter(|a| a.status == "ok" && social::can_post(&a.platform))
            .map(|a| crate::kotha::SocialTarget {
                id: a.id,
                platform: a.platform,
                name: a.name,
            })
            .collect(),
        _ => Vec::new(),
    };
    let dropship = tenancy::dropship::supplier(&auth.pool, actor, tenant_id, "cj")
        .await
        .is_ok_and(|s| s.enabled);
    Ok(Situation {
        org_name: org.name,
        goal_workspace,
        workspaces: all.iter().map(|w| w.id).collect(),
        markets,
        social,
        dropship,
    })
}

/// What Kotha ko can do and which models may be picked. Any member.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/kotha-ko", tag = "kotha",
    params(("tenant_id" = Uuid, Path)),
    responses((status = 200, body = KothaStatus), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn status(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
) -> Result<Json<KothaStatus>, ApiError> {
    let auth = auth_state(&state)?;
    let models = tenancy::kotha::models(&auth.pool, s.user.id, tenant_id).await?;
    let here = situation(auth, s.user.id, tenant_id).await?;
    Ok(Json(KothaStatus {
        listen: !models.listen.is_empty(),
        speak: !models.speak.is_empty(),
        pictures: !models.image.is_empty(),
        live: !models.live.is_empty(),
        live_max_seconds: crate::kotha_live::MAX_SECONDS,
        models,
        can_start_goals: here.goal_workspace.is_some(),
        markets: here.markets,
        max_seconds: ai::speech::MAX_SECONDS,
    }))
}

/// Talk to Kotha ko. It may start goals (which wait for the person to
/// confirm), look things up, set price alerts and draw pictures, all as the
/// person. Any member; charged in credits. At most 40 messages every 10
/// minutes.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/kotha-ko/messages", tag = "kotha",
    params(("tenant_id" = Uuid, Path)), request_body = KothaInput,
    responses((status = 200, body = KothaReply),
              (status = 402, description = "No credits left", body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope),
              (status = 409, description = "`assistant_not_set_up`", body = platform_core::ErrorEnvelope),
              (status = 422, description = "`messages`: `invalid`; `photo`: `invalid`; `model_id`: `invalid`", body = platform_core::ErrorEnvelope),
              (status = 429, body = platform_core::ErrorEnvelope),
              (status = 503, description = "The model failed; `reason` says how", body = platform_core::ErrorEnvelope)))]
pub async fn message(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
    Json(body): Json<KothaInput>,
) -> Result<Json<KothaReply>, ApiError> {
    let auth = auth_state(&state)?;
    let actor = s.user.id;
    if body.messages.is_empty()
        || body.messages.len() > 200
        || body
            .messages
            .iter()
            .any(|t| !matches!(t.role.as_str(), "user" | "assistant"))
    {
        return Err(TenancyError::field("messages", "invalid").into());
    }
    let photo = match body.photo {
        Some(p) if kotha::check_photo(&p) => Some(p),
        Some(_) => return Err(TenancyError::field("photo", "invalid").into()),
        None => None,
    };
    enforce(
        auth,
        &[
            Limit {
                key: format!("kotha:{actor}"),
                max: 40,
                window: Duration::from_secs(10 * 60),
            },
            Limit {
                key: format!("kotha-org:{tenant_id}"),
                max: 800,
                window: Duration::from_secs(10 * 60),
            },
        ],
    )
    .await?;
    tenancy::voice::check(&auth.pool, actor, tenant_id).await?;
    let models = tenancy::kotha::models(&auth.pool, actor, tenant_id).await?;
    if body
        .model_id
        .is_some_and(|id| !models.chat.iter().any(|m| m.id == id))
    {
        return Err(TenancyError::field("model_id", "invalid").into());
    }
    let picture_model = body
        .picture_model_id
        .filter(|id| models.image.iter().any(|m| m.id == *id))
        .or_else(|| models.image.first().map(|m| m.id));
    let target = {
        let mut conn = auth
            .admin_pool
            .acquire()
            .await
            .map_err(|e| ApiError::internal(&e))?;
        admin::ai::runtime_target(&mut conn, &auth.secrets, body.model_id)
            .await?
            .ok_or(TenancyError::Conflict("assistant_not_set_up"))?
    };
    let here = situation(auth, actor, tenant_id).await?;
    let asker = Asker {
        auth,
        actor,
        actor_name: &s.user.display_name,
        tenant_id,
        org_name: &here.org_name,
        meta: meta.request_meta(),
        goal_workspace: here.goal_workspace,
        workspaces: here.workspaces.clone(),
        markets: here.markets.clone(),
        social: here.social.clone(),
        dropship: here.dropship,
        picture_model,
        language: crate::routes::voice::asked_language(body.language.as_deref()),
    };
    let today = time::OffsetDateTime::now_utc().date().to_string();
    let messages = kotha::conversation(kotha::instructions(&asker, &today), &body.messages, photo)
        .ok_or_else(|| TenancyError::field("messages", "invalid"))?;
    kotha::reply(&asker, &target, messages)
        .await
        .map(Json)
        .map_err(|code| {
            ApiError::new(ErrorCode::ServiceUnavailable).with_details(json!({ "reason": code }))
        })
}

/// Options for a live conversation.
#[derive(Debug, Deserialize, utoipa::IntoParams)]
pub struct LiveQuery {
    /// `bn`, `en` or `auto` (default: the person's language).
    #[serde(default)]
    pub language: Option<String>,
    /// The realtime model; omit for the default.
    #[serde(default)]
    pub model_id: Option<Uuid>,
    /// The picture model; omit for the default.
    #[serde(default)]
    pub picture_model_id: Option<Uuid>,
}

/// Talk with Kotha ko live (a WebSocket; see `kotha_live` for the
/// messages). Hands-free, and the person may speak over a reply. It may do
/// what Kotha ko does, as the person. Any member, one live conversation at
/// a time, at most 15 minutes; charged in credits per reply. Only from the
/// site's own pages (`Origin`).
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/kotha-ko/live", tag = "kotha",
    params(("tenant_id" = Uuid, Path), LiveQuery),
    responses((status = 101, description = "The conversation starts"),
              (status = 402, description = "No credits left", body = platform_core::ErrorEnvelope),
              (status = 403, description = "Not from the site's own pages", body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope),
              (status = 409, description = "`live_not_set_up`, `already_live`", body = platform_core::ErrorEnvelope),
              (status = 422, description = "`model_id`: `invalid`", body = platform_core::ErrorEnvelope),
              (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn live(
    State(state): State<AppState>,
    meta: ClientMeta,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
    axum::extract::Query(q): axum::extract::Query<LiveQuery>,
    headers: axum::http::HeaderMap,
    upgrade: axum::extract::ws::WebSocketUpgrade,
) -> Result<axum::response::Response, ApiError> {
    let auth = auth_state(&state)?;
    let actor = s.user.id;
    // A WebSocket isn't covered by the site's form protection: only the
    // site's own pages may open one.
    let origin = headers
        .get(axum::http::header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if !auth.allowed_origins.iter().any(|o| o == origin) {
        return Err(ApiError::new(ErrorCode::Forbidden));
    }
    enforce(
        auth,
        &[
            Limit {
                key: format!("kotha-live:{actor}"),
                max: 20,
                window: Duration::from_secs(10 * 60),
            },
            Limit {
                key: format!("kotha-live-org:{tenant_id}"),
                max: 300,
                window: Duration::from_secs(10 * 60),
            },
        ],
    )
    .await?;
    tenancy::voice::check(&auth.pool, actor, tenant_id).await?;
    let models = tenancy::kotha::models(&auth.pool, actor, tenant_id).await?;
    if q.model_id
        .is_some_and(|id| !models.live.iter().any(|m| m.id == id))
    {
        return Err(TenancyError::field("model_id", "invalid").into());
    }
    let picture_model = q
        .picture_model_id
        .filter(|id| models.image.iter().any(|m| m.id == *id))
        .or_else(|| models.image.first().map(|m| m.id));
    let target = {
        let mut conn = auth
            .admin_pool
            .acquire()
            .await
            .map_err(|e| ApiError::internal(&e))?;
        admin::ai::realtime_target(&mut conn, &auth.secrets, q.model_id)
            .await?
            .ok_or(TenancyError::Conflict("live_not_set_up"))?
    };
    let seat =
        crate::kotha_live::Seat::take(actor).ok_or(TenancyError::Conflict("already_live"))?;
    let here = situation(auth, actor, tenant_id).await?;
    let language = crate::routes::voice::asked_language(q.language.as_deref());
    let user_name = s.user.display_name.clone();
    let request_meta = meta.request_meta();
    let state = state.clone();
    Ok(upgrade
        .max_message_size(1 << 20)
        .on_upgrade(move |socket| async move {
            let Ok(auth) = auth_state(&state) else {
                return;
            };
            let asker = Asker {
                auth,
                actor,
                actor_name: &user_name,
                tenant_id,
                org_name: &here.org_name,
                meta: request_meta,
                goal_workspace: here.goal_workspace,
                workspaces: here.workspaces.clone(),
                markets: here.markets.clone(),
                social: here.social.clone(),
                dropship: here.dropship,
                picture_model,
                language,
            };
            let today = time::OffsetDateTime::now_utc().date().to_string();
            let live = crate::kotha_live::Live {
                instructions: crate::kotha_live::instructions(&asker, &today),
                target,
                language,
            };
            crate::kotha_live::run(socket, asker, live, seat).await;
        }))
}
