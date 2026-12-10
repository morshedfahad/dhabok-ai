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

struct Situation {
    org_name: String,
    goal_workspace: Option<Uuid>,
    workspaces: Vec<Uuid>,
    markets: Vec<String>,
    social: Vec<crate::kotha::SocialTarget>,
}

async fn situation(auth: &AuthState, actor: Uuid, tenant_id: Uuid) -> Result<Situation, ApiError> {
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
    Ok(Situation {
        org_name: org.name,
        goal_workspace,
        workspaces: all.iter().map(|w| w.id).collect(),
        markets,
        social,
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
