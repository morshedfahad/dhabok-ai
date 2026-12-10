//! Voice: speak to Dhabok and hear its answers (Azure OpenAI or Azure
//! Speech models, as staff set up; a person may pick which).
//!
//! - `GET …/voice` says what is set up.
//! - `POST …/voice/transcribe?language=bn` takes a short recording (16 kHz,
//!   16-bit, mono WAV, at most 30 seconds) and returns the words.
//! - `POST …/voice/speak` returns text read aloud, as MP3.
//!
//! What is heard only becomes text for the person to send; it does nothing
//! by itself. Both calls are charged to the organization in credits.

use std::time::{Duration, Instant};

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse as _, Response};
use platform_core::ErrorCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tenancy::error::TenancyError;
use tenancy::voice::{self, VoiceUse};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::{AuthState, Limit, RequireSession, auth_state, enforce};
use crate::error::ApiError;
use crate::state::AppState;

/// Largest recording accepted, in bytes: 30 seconds of 16 kHz, 16-bit mono
/// WAV is about 940 KiB; the edge allows 1 MiB.
pub const BODY_MAX: usize = 1024 * 1024;

/// What voice features are set up.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct VoiceStatus {
    /// Speaking to Dhabok works (a listening model is switched on).
    pub listen: bool,
    /// Answers can be read aloud (a speaking model is switched on).
    pub speak: bool,
    /// Longest recording, in seconds.
    pub max_seconds: u32,
}

/// The language spoken, and which listening model to use.
#[derive(Debug, Deserialize, ToSchema, utoipa::IntoParams)]
pub struct LanguageQuery {
    /// `bn` or `en`; omit (or `auto`) to let the model hear it.
    #[serde(default)]
    pub language: Option<String>,
    /// A switched-on listening model; omit for the default.
    #[serde(default)]
    pub model_id: Option<Uuid>,
}

/// What was heard.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Transcript {
    /// Empty when nothing was heard.
    pub text: String,
}

/// Text to read aloud.
#[derive(Debug, Deserialize, ToSchema)]
pub struct SpeakInput {
    /// Markdown is fine: marks and links are left out, and long text is cut
    /// to about 2,000 characters.
    pub text: String,
    /// `bn` or `en`; omit to guess from the text.
    #[serde(default)]
    pub language: Option<String>,
    /// A switched-on speaking model; omit for the default.
    #[serde(default)]
    pub model_id: Option<Uuid>,
}

/// The language asked for, if any (`auto` and unknown values: none).
pub fn asked_language(value: Option<&str>) -> Option<&'static str> {
    match value.map(str::trim) {
        Some(v) if v.eq_ignore_ascii_case("bn") || v.to_ascii_lowercase().starts_with("bn-") => {
            Some("bn")
        }
        Some(v) if v.eq_ignore_ascii_case("en") || v.to_ascii_lowercase().starts_with("en-") => {
            Some("en")
        }
        _ => None,
    }
}

fn language(value: Option<&str>) -> &'static str {
    match value.map(str::trim) {
        Some(v) if v.eq_ignore_ascii_case("bn") || v.to_ascii_lowercase().starts_with("bn-") => {
            "bn"
        }
        _ => "en",
    }
}

/// `bn` when the text is mostly Bangla letters.
pub fn guess_language(text: &str) -> &'static str {
    let (mut bangla, mut latin) = (0_usize, 0_usize);
    for c in text.chars() {
        if ('\u{0980}'..='\u{09FF}').contains(&c) {
            bangla += 1;
        } else if c.is_ascii_alphabetic() {
            latin += 1;
        }
    }
    if bangla > latin { "bn" } else { "en" }
}

fn not_set_up() -> ApiError {
    TenancyError::Conflict("voice_not_set_up").into()
}

fn provider_error(code: &str) -> ApiError {
    ApiError::new(ErrorCode::ServiceUnavailable).with_details(json!({ "reason": code }))
}

async fn limits(auth: &AuthState, actor: Uuid, tenant_id: Uuid) -> Result<(), ApiError> {
    enforce(
        auth,
        &[
            Limit {
                key: format!("voice:{actor}"),
                max: 60,
                window: Duration::from_secs(10 * 60),
            },
            Limit {
                key: format!("voice-org:{tenant_id}"),
                max: 1_200,
                window: Duration::from_secs(10 * 60),
            },
        ],
    )
    .await
}

async fn record(auth: &AuthState, actor: Uuid, tenant_id: Uuid, use_: VoiceUse<'_>) {
    if let Err(e) = voice::record(&auth.pool, actor, tenant_id, use_).await {
        tracing::error!(error = %e, "recording voice usage failed");
    }
}

/// What voice features are set up. Any member.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/voice", tag = "voice",
    params(("tenant_id" = Uuid, Path)),
    responses((status = 200, body = VoiceStatus), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn status(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
) -> Result<Json<VoiceStatus>, ApiError> {
    let auth = auth_state(&state)?;
    tenancy::tenants::get(&auth.pool, s.user.id, tenant_id).await?;
    let mut conn = auth
        .admin_pool
        .acquire()
        .await
        .map_err(|e| ApiError::internal(&e))?;
    let (listen, speak) = admin::ai::speech_available(&mut conn).await?;
    Ok(Json(VoiceStatus {
        listen,
        speak,
        max_seconds: ai::speech::MAX_SECONDS,
    }))
}

/// Turn a short recording into words. The body is 16 kHz, 16-bit, mono WAV
/// (`audio/wav`), at most 30 seconds. Any member; charged in credits. At
/// most 60 voice calls every 10 minutes.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/voice/transcribe", tag = "voice",
    params(("tenant_id" = Uuid, Path), LanguageQuery),
    request_body(content = Vec<u8>, content_type = "audio/wav"),
    responses((status = 200, body = Transcript),
              (status = 402, description = "No credits left", body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope),
              (status = 409, description = "`voice_not_set_up`", body = platform_core::ErrorEnvelope),
              (status = 422, description = "`audio`: `invalid` or `too_long`", body = platform_core::ErrorEnvelope),
              (status = 429, body = platform_core::ErrorEnvelope),
              (status = 503, description = "The speech service failed; `reason` says how", body = platform_core::ErrorEnvelope)))]
pub async fn transcribe(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
    Query(q): Query<LanguageQuery>,
    body: Bytes,
) -> Result<Json<Transcript>, ApiError> {
    let auth = auth_state(&state)?;
    let actor = s.user.id;
    let seconds =
        ai::speech::wav_seconds(&body).ok_or_else(|| TenancyError::field("audio", "invalid"))?;
    if seconds > f64::from(ai::speech::MAX_SECONDS) + 0.5 {
        return Err(TenancyError::field("audio", "too_long").into());
    }
    limits(auth, actor, tenant_id).await?;
    voice::check(&auth.pool, actor, tenant_id).await?;
    let target = {
        let mut conn = auth
            .admin_pool
            .acquire()
            .await
            .map_err(|e| ApiError::internal(&e))?;
        admin::ai::media_target(
            &mut conn,
            &auth.secrets,
            "speech_to_text",
            asked_language(q.language.as_deref()),
            q.model_id,
        )
        .await?
        .ok_or_else(not_set_up)?
    };
    let started = Instant::now();
    let outcome = target
        .transcribe(
            &auth.ai_http,
            asked_language(q.language.as_deref()),
            body.to_vec(),
        )
        .await;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let units = seconds.ceil().max(1.0) as u32;
    record(
        auth,
        actor,
        tenant_id,
        VoiceUse {
            model_id: target.model_id,
            units,
            latency_ms: u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX),
            error: outcome.as_ref().err().map(ai::AiError::code),
        },
    )
    .await;
    match outcome {
        Ok(text) => Ok(Json(Transcript { text })),
        Err(e) => Err(provider_error(e.code())),
    }
}

/// Read text aloud; the answer is MP3 audio (`audio/mpeg`). Any member;
/// charged in credits. Shares the voice limit with listening.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/voice/speak", tag = "voice",
    params(("tenant_id" = Uuid, Path)), request_body = SpeakInput,
    responses((status = 200, description = "MP3 audio", content_type = "audio/mpeg", body = Vec<u8>),
              (status = 402, description = "No credits left", body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope),
              (status = 409, description = "`voice_not_set_up`", body = platform_core::ErrorEnvelope),
              (status = 422, description = "`text`: `required`", body = platform_core::ErrorEnvelope),
              (status = 429, body = platform_core::ErrorEnvelope),
              (status = 503, description = "The speech service failed; `reason` says how", body = platform_core::ErrorEnvelope)))]
pub async fn speak(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
    Json(body): Json<SpeakInput>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let actor = s.user.id;
    let text = ai::speech::speakable(&body.text);
    if text.is_empty() {
        return Err(TenancyError::field("text", "required").into());
    }
    limits(auth, actor, tenant_id).await?;
    voice::check(&auth.pool, actor, tenant_id).await?;
    let lang = body
        .language
        .as_deref()
        .map_or_else(|| guess_language(&text), |l| language(Some(l)));
    let target = {
        let mut conn = auth
            .admin_pool
            .acquire()
            .await
            .map_err(|e| ApiError::internal(&e))?;
        admin::ai::media_target(
            &mut conn,
            &auth.secrets,
            "text_to_speech",
            Some(lang),
            body.model_id,
        )
        .await?
        .ok_or_else(not_set_up)?
    };
    let started = Instant::now();
    let outcome = target.speak(&auth.ai_http, &text).await;
    record(
        auth,
        actor,
        tenant_id,
        VoiceUse {
            model_id: target.model_id,
            units: u32::try_from(text.chars().count()).unwrap_or(u32::MAX),
            latency_ms: u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX),
            error: outcome.as_ref().err().map(ai::AiError::code),
        },
    )
    .await;
    match outcome {
        Ok(audio) => Ok((
            [
                (header::CONTENT_TYPE, "audio/mpeg"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            audio,
        )
            .into_response()),
        Err(e) => Err(provider_error(e.code())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_languages() {
        assert_eq!(language(Some("bn")), "bn");
        assert_eq!(language(Some("bn-BD")), "bn");
        assert_eq!(language(Some("en")), "en");
        assert_eq!(language(None), "en");
        assert_eq!(asked_language(Some("auto")), None);
        assert_eq!(asked_language(Some("en-US")), Some("en"));
        assert_eq!(guess_language("আপনার লক্ষ্য কী? OK"), "bn");
        assert_eq!(guess_language("Your goal is ready"), "en");
    }
}
