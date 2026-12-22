//! Admin Portal: AI providers and models (roadmap step 4, part A), and
//! agent templates (part B).

use std::time::{Duration, Instant};

use admin::agent_templates::{TemplateInput, TemplateView};
use admin::ai::{
    ModelInput, ModelTestResult, ModelView, ProviderInput, ProviderUpdate, ProviderView,
};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse as _, Response};
use uuid::Uuid;

use crate::auth::{ClientMeta, Limit, auth_state, enforce};
use crate::error::ApiError;
use crate::routes::admin::{DENIED, Staff, db_error, request_meta};
use crate::routes::admin_settings::{admin_conn, admin_tx};
use crate::state::AppState;

/// Every AI provider. API keys are never returned. Needs `admin.ai.read`.
#[utoipa::path(get, path = "/api/v1/admin/ai/providers", tag = "admin",
    responses(
        (status = 200, description = "Providers", body = [ProviderView]),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn list_providers(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<Vec<ProviderView>>, ApiError> {
    let mut conn = admin_conn(&state).await?;
    Ok(Json(
        admin::ai::list_providers(&mut conn, &staff.access).await?,
    ))
}

/// Connect a provider. Azure OpenAI only: the endpoint must be an
/// `https://<resource>.openai.azure.com` (or `.cognitiveservices.azure.com`)
/// address. The key is stored encrypted. Needs `admin.ai.manage`.
#[utoipa::path(post, path = "/api/v1/admin/ai/providers", tag = "admin", request_body = ProviderInput,
    responses(
        (status = 201, description = "Created", body = ProviderView),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 422, description = "Invalid field", body = platform_core::ErrorEnvelope)))]
pub async fn create_provider(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Json(body): Json<ProviderInput>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let mut tx = admin_tx(&state).await?;
    let id = admin::ai::create_provider(
        &mut tx,
        &staff.access,
        &auth.secrets,
        auth.ai_endpoints,
        &body,
        &request_meta(&meta),
    )
    .await?;
    let view = admin::ai::get_provider(&mut tx, &staff.access, id).await?;
    tx.commit().await.map_err(db_error)?;
    Ok((StatusCode::CREATED, Json(view)).into_response())
}

/// One provider. Needs `admin.ai.read`.
#[utoipa::path(get, path = "/api/v1/admin/ai/providers/{provider_id}", tag = "admin",
    params(("provider_id" = Uuid, Path)),
    responses(
        (status = 200, description = "Provider", body = ProviderView),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "No such provider", body = platform_core::ErrorEnvelope)))]
pub async fn get_provider(
    State(state): State<AppState>,
    staff: Staff,
    Path(id): Path<Uuid>,
) -> Result<Json<ProviderView>, ApiError> {
    let mut conn = admin_conn(&state).await?;
    Ok(Json(
        admin::ai::get_provider(&mut conn, &staff.access, id).await?,
    ))
}

/// Change a provider. Leave `api_key` empty to keep the saved key; a new
/// endpoint needs the key again. Needs `admin.ai.manage`.
#[utoipa::path(put, path = "/api/v1/admin/ai/providers/{provider_id}", tag = "admin",
    request_body = ProviderUpdate, params(("provider_id" = Uuid, Path)),
    responses(
        (status = 204, description = "Saved"),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "No such provider", body = platform_core::ErrorEnvelope),
        (status = 422, description = "Invalid field", body = platform_core::ErrorEnvelope)))]
pub async fn update_provider(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path(id): Path<Uuid>,
    Json(body): Json<ProviderUpdate>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    let mut tx = admin_tx(&state).await?;
    admin::ai::update_provider(
        &mut tx,
        &staff.access,
        &auth.secrets,
        auth.ai_endpoints,
        id,
        &body,
        &request_meta(&meta),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Every model with its last 30 days of usage. Needs `admin.ai.read`.
#[utoipa::path(get, path = "/api/v1/admin/ai/models", tag = "admin",
    responses(
        (status = 200, description = "Models, default first", body = [ModelView]),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn list_models(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<Vec<ModelView>>, ApiError> {
    let mut conn = admin_conn(&state).await?;
    Ok(Json(
        admin::ai::list_models(&mut conn, &staff.access).await?,
    ))
}

/// Add a provider's deployment as a model. Needs `admin.ai.manage`.
#[utoipa::path(post, path = "/api/v1/admin/ai/models", tag = "admin", request_body = ModelInput,
    responses(
        (status = 201, description = "Created", body = ModelView),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 409, description = "`deployment_taken`", body = platform_core::ErrorEnvelope),
        (status = 422, description = "Invalid field", body = platform_core::ErrorEnvelope)))]
pub async fn create_model(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Json(body): Json<ModelInput>,
) -> Result<Response, ApiError> {
    let mut tx = admin_tx(&state).await?;
    let id = admin::ai::create_model(&mut tx, &staff.access, &body, &request_meta(&meta)).await?;
    let view = admin::ai::get_model(&mut tx, &staff.access, id).await?;
    tx.commit().await.map_err(db_error)?;
    Ok((StatusCode::CREATED, Json(view)).into_response())
}

/// One model. Needs `admin.ai.read`.
#[utoipa::path(get, path = "/api/v1/admin/ai/models/{model_id}", tag = "admin",
    params(("model_id" = Uuid, Path)),
    responses(
        (status = 200, description = "Model", body = ModelView),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "No such model", body = platform_core::ErrorEnvelope)))]
pub async fn get_model(
    State(state): State<AppState>,
    staff: Staff,
    Path(id): Path<Uuid>,
) -> Result<Json<ModelView>, ApiError> {
    let mut conn = admin_conn(&state).await?;
    Ok(Json(
        admin::ai::get_model(&mut conn, &staff.access, id).await?,
    ))
}

/// Change a model's name, prices, limits, on/off and default. Needs
/// `admin.ai.manage`.
#[utoipa::path(put, path = "/api/v1/admin/ai/models/{model_id}", tag = "admin",
    request_body = ModelInput, params(("model_id" = Uuid, Path)),
    responses(
        (status = 204, description = "Saved"),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "No such model", body = platform_core::ErrorEnvelope),
        (status = 422, description = "Invalid field", body = platform_core::ErrorEnvelope)))]
pub async fn update_model(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path(id): Path<Uuid>,
    Json(body): Json<ModelInput>,
) -> Result<Response, ApiError> {
    let mut tx = admin_tx(&state).await?;
    admin::ai::update_model(&mut tx, &staff.access, id, &body, &request_meta(&meta)).await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Send a short test message to the model and show its reply, tokens and
/// cost (speaking models read a line aloud; listening models hear a second
/// of silence). Works for switched-off models too. The call is recorded as usage.
/// Needs `admin.ai.manage`. At most 10 every 15 minutes.
#[utoipa::path(post, path = "/api/v1/admin/ai/models/{model_id}/test", tag = "admin",
    params(("model_id" = Uuid, Path)),
    responses(
        (status = 200, description = "Tried; see `ok`", body = ModelTestResult),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "No such model", body = platform_core::ErrorEnvelope),
        (status = 409, description = "`key_unreadable`: enter the key again", body = platform_core::ErrorEnvelope),
        (status = 429, description = "Too many tests", body = platform_core::ErrorEnvelope)))]
pub async fn test_model(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path(id): Path<Uuid>,
) -> Result<Json<ModelTestResult>, ApiError> {
    let auth = auth_state(&state)?;
    staff.access.require(admin::AdminPermission::AiManage)?;
    enforce(
        auth,
        &[Limit {
            key: format!("ai-test:{}", staff.session.user.id),
            max: 10,
            window: Duration::from_secs(15 * 60),
        }],
    )
    .await?;
    // No transaction is held during the provider call.
    let target = {
        let mut conn = admin_conn(&state).await?;
        admin::ai::target_for_test(&mut conn, &staff.access, &auth.secrets, id).await?
    };
    let request = ai::ChatRequest {
        messages: vec![
            ai::Message::new(
                ai::Role::System,
                "You are checking that a connection works. Answer in one short line.".to_owned(),
            ),
            ai::Message::new(
                ai::Role::User,
                "Say hello in English and in Bangla.".to_owned(),
            ),
        ],
        max_output_tokens: 1024,
        tools: Vec::new(),
    };
    let media = {
        let mut conn = admin_conn(&state).await?;
        admin::ai::media_for_test(&mut conn, &staff.access, &auth.secrets, id).await?
    };
    let started = Instant::now();
    let done = |text: String, units: u32| ai::Completion {
        text,
        usage: ai::TokenUsage {
            input_tokens: units,
            output_tokens: 0,
        },
        finish_reason: None,
        tool_calls: Vec::new(),
        raw: None,
    };
    let outcome = if let Some(media) = media.as_ref().filter(|_| target.kind == "text_to_speech") {
        // Speaking: read a short line aloud; usage counts characters.
        let line = if ai::speech::language_of(&target.deployment) == "bn" {
            "হ্যালো, আমি ধাবক।"
        } else {
            "Hello, this is Dhabok. হ্যালো, আমি ধাবক।"
        };
        media.speak(&auth.ai_http, line).await.map(|audio| {
            done(
                format!("{} KB of audio", audio.len().div_ceil(1024)),
                u32::try_from(line.chars().count()).unwrap_or(0),
            )
        })
    } else if let Some(media) = media.as_ref().filter(|_| target.kind == "speech_to_text") {
        // Listening: one second of silence; usage counts seconds.
        media
            .transcribe(&auth.ai_http, None, silent_wav(1))
            .await
            .map(|text| {
                done(
                    if text.is_empty() {
                        "Connected (heard silence)".to_owned()
                    } else {
                        text
                    },
                    1,
                )
            })
    } else if let Some(media) = media.as_ref().filter(|_| target.kind == "image") {
        // Pictures: one small picture; usage counts 1,000 units a picture.
        media
            .draw(
                &auth.ai_http,
                "A small blue paper boat on calm water, simple flat illustration",
                "1024x1024",
            )
            .await
            .map(|png| {
                done(
                    format!("A picture of {} KB", png.len().div_ceil(1024)),
                    1_000,
                )
            })
    } else if target.kind == "realtime" {
        // Live voice: a short spoken hello over the realtime connection.
        let voice = {
            let mut conn = admin_conn(&state).await?;
            admin::ai::get_model(&mut conn, &staff.access, id)
                .await?
                .voice
        };
        ai::realtime::check(
            &target.client,
            &target.deployment,
            ai::realtime::voice_or_default(voice.as_deref()),
        )
        .await
        .map(|(text, usage)| ai::Completion {
            text,
            usage: ai::TokenUsage {
                input_tokens: usage.input(),
                output_tokens: usage.output(),
            },
            finish_reason: None,
            tool_calls: Vec::new(),
            raw: None,
        })
    } else if target.kind == "embedding" {
        // An embedding model makes vectors, not replies.
        target
            .client
            .embed(
                &auth.ai_http,
                &target.deployment,
                &["Hello".to_owned(), "হ্যালো".to_owned()],
            )
            .await
            .map(|e| ai::Completion {
                text: format!(
                    "{} vectors of {} numbers",
                    e.vectors.len(),
                    ai::azure::EMBEDDING_DIMENSIONS
                ),
                usage: ai::TokenUsage {
                    input_tokens: e.input_tokens,
                    output_tokens: 0,
                },
                finish_reason: None,
                tool_calls: Vec::new(),
                raw: None,
            })
    } else {
        target
            .client
            .complete(&auth.ai_http, &target.deployment, &request)
            .await
    };
    let latency = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
    let mut tx = admin_tx(&state).await?;
    let result = admin::ai::record_test(
        &mut tx,
        &staff.access,
        target.model_id,
        &outcome,
        latency,
        &request_meta(&meta),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(Json(result))
}

/// `seconds` of silence as 16 kHz, 16-bit, mono WAV.
fn silent_wav(seconds: u32) -> Vec<u8> {
    let data = seconds * 32_000;
    let mut w = Vec::with_capacity(44 + data as usize);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&16_000u32.to_le_bytes());
    w.extend_from_slice(&32_000u32.to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data.to_le_bytes());
    w.resize(44 + data as usize, 0);
    w
}

// ---------- agent templates ----------

/// Every agent template, drafts included. Needs `admin.ai.read`.
#[utoipa::path(get, path = "/api/v1/admin/ai/agent-templates", tag = "admin",
    responses(
        (status = 200, description = "Templates, in order", body = [TemplateView]),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn list_agent_templates(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<Vec<TemplateView>>, ApiError> {
    let mut conn = admin_conn(&state).await?;
    Ok(Json(
        admin::agent_templates::list(&mut conn, &staff.access).await?,
    ))
}

/// Add an agent template. Published templates are offered to every
/// organization. Needs `admin.ai.manage`.
#[utoipa::path(post, path = "/api/v1/admin/ai/agent-templates", tag = "admin", request_body = TemplateInput,
    responses(
        (status = 201, description = "Created", body = TemplateView),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 422, description = "Invalid field", body = platform_core::ErrorEnvelope)))]
pub async fn create_agent_template(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Json(body): Json<TemplateInput>,
) -> Result<Response, ApiError> {
    let mut tx = admin_tx(&state).await?;
    let id =
        admin::agent_templates::create(&mut tx, &staff.access, &body, &request_meta(&meta)).await?;
    let view = admin::agent_templates::get(&mut tx, &staff.access, id).await?;
    tx.commit().await.map_err(db_error)?;
    Ok((StatusCode::CREATED, Json(view)).into_response())
}

/// One agent template. Needs `admin.ai.read`.
#[utoipa::path(get, path = "/api/v1/admin/ai/agent-templates/{template_id}", tag = "admin",
    params(("template_id" = Uuid, Path)),
    responses(
        (status = 200, description = "Template", body = TemplateView),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "No such template", body = platform_core::ErrorEnvelope)))]
pub async fn get_agent_template(
    State(state): State<AppState>,
    staff: Staff,
    Path(id): Path<Uuid>,
) -> Result<Json<TemplateView>, ApiError> {
    let mut conn = admin_conn(&state).await?;
    Ok(Json(
        admin::agent_templates::get(&mut conn, &staff.access, id).await?,
    ))
}

/// Change an agent template. Agents already made from it keep their own
/// copy. Needs `admin.ai.manage`.
#[utoipa::path(put, path = "/api/v1/admin/ai/agent-templates/{template_id}", tag = "admin",
    request_body = TemplateInput, params(("template_id" = Uuid, Path)),
    responses(
        (status = 204, description = "Saved"),
        (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
        (status = 404, description = "No such template", body = platform_core::ErrorEnvelope),
        (status = 422, description = "Invalid field", body = platform_core::ErrorEnvelope)))]
pub async fn update_agent_template(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path(id): Path<Uuid>,
    Json(body): Json<TemplateInput>,
) -> Result<Response, ApiError> {
    let mut tx = admin_tx(&state).await?;
    admin::agent_templates::update(&mut tx, &staff.access, id, &body, &request_meta(&meta)).await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
