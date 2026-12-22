//! AI providers and models (roadmap step 4, part A).
//!
//! Staff connect a provider (Azure OpenAI: endpoint, optional API version,
//! API key sealed with the master key and never returned) and add its
//! deployments as models, with limits and provider prices for cost
//! tracking. A model can be tested from the Admin Portal; the test is
//! recorded as usage. Needs `admin.ai.read` to see, `admin.ai.manage` to
//! change. Every change is audited.

use ai::endpoint::EndpointPolicy;
use infrastructure::crypto::SecretBox;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::RequestMeta;
use crate::access::{AdminPermission, PlatformAccess};
use crate::audit::{self, Actor};
use crate::error::AdminError;

const NAME_MAX: usize = 80;
const KEY_MAX: usize = 512;

fn key_context(provider_id: Uuid) -> String {
    format!("ai_provider_key:{provider_id}")
}

fn invalid(field: &'static str) -> AdminError {
    AdminError::Validation {
        field,
        code: "invalid",
    }
}

fn check_name(name: &str) -> Result<String, AdminError> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
        return Err(invalid("name"));
    }
    Ok(name.to_owned())
}

fn check_api_version(v: Option<&str>) -> Result<Option<String>, AdminError> {
    let Some(v) = v.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let b = v.as_bytes();
    let date_ok = b.len() >= 10
        && b[..10].iter().enumerate().all(|(i, c)| {
            if i == 4 || i == 7 {
                *c == b'-'
            } else {
                c.is_ascii_digit()
            }
        });
    if date_ok && (b.len() == 10 || &v[10..] == "-preview") {
        Ok(Some(v.to_owned()))
    } else {
        Err(invalid("api_version"))
    }
}

/// Checks an endpoint for its provider kind, and the API version (speech
/// has none).
fn check_endpoint(
    kind: &str,
    endpoint: &str,
    api_version: Option<&str>,
    policy: EndpointPolicy,
) -> Result<(String, Option<String>), AdminError> {
    match kind {
        "azure_openai" => Ok((
            ai::endpoint::check_azure(endpoint, policy).map_err(|()| invalid("endpoint"))?,
            check_api_version(api_version)?,
        )),
        "openai" | "anthropic" => {
            if api_version.is_some_and(|v| !v.trim().is_empty()) {
                return Err(invalid("api_version"));
            }
            Ok((
                ai::endpoint::check_direct(kind, endpoint, policy)
                    .map_err(|()| invalid("endpoint"))?,
                None,
            ))
        }
        "azure_speech" => {
            if api_version.is_some_and(|v| !v.trim().is_empty()) {
                return Err(invalid("api_version"));
            }
            Ok((
                ai::endpoint::check_azure_speech(endpoint, policy)
                    .map_err(|()| invalid("endpoint"))?,
                None,
            ))
        }
        _ => Err(invalid("kind")),
    }
}

/// The model kinds each provider kind serves.
fn kind_fits(provider_kind: &str, model_kind: &str) -> bool {
    matches!(
        (provider_kind, model_kind),
        (
            "azure_openai",
            "chat" | "embedding" | "speech_to_text" | "text_to_speech" | "image" | "realtime"
        ) | ("azure_speech", "speech_to_text" | "text_to_speech")
            | ("openai", "chat" | "embedding")
            | ("anthropic", "chat")
    )
}

fn check_key(key: &str) -> Result<String, AdminError> {
    let key = key.trim();
    if key.len() < 8 || key.len() > KEY_MAX || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(invalid("api_key"));
    }
    Ok(key.to_owned())
}

// ---------- providers ----------

/// A provider connection, as staff see it. The key is never returned.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ProviderView {
    pub id: Uuid,
    /// `azure_openai` (chat, embedding and other models), `azure_speech`
    /// (listening and speaking), `openai` (chat and embedding) or
    /// `anthropic` (chat). Only Azure OpenAI takes an API version; OpenAI and
    /// Anthropic use their own address (empty endpoint).
    pub kind: String,
    pub name: String,
    pub endpoint: String,
    /// Empty: the provider's v1 API.
    pub api_version: Option<String>,
    pub enabled: bool,
    /// Always true: a provider can't be saved without a key.
    pub key_set: bool,
    pub model_count: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// A new provider.
#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct ProviderInput {
    /// `azure_openai` (chat, embedding and other models), `azure_speech`
    /// (listening and speaking), `openai` (chat and embedding) or
    /// `anthropic` (chat). Only Azure OpenAI takes an API version; OpenAI and
    /// Anthropic use their own address (empty endpoint).
    pub kind: String,
    pub name: String,
    /// Like `https://my-resource.openai.azure.com`.
    pub endpoint: String,
    /// Leave empty for the v1 API, or a dated version like `2025-04-01-preview`.
    #[serde(default)]
    pub api_version: Option<String>,
    pub api_key: String,
}

/// Changes to a provider. `api_key` empty or missing keeps the saved key.
#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct ProviderUpdate {
    pub name: String,
    pub endpoint: String,
    #[serde(default)]
    pub api_version: Option<String>,
    pub enabled: bool,
    #[serde(default)]
    pub api_key: Option<String>,
}

type ProviderRow = (
    Uuid,
    String,
    String,
    String,
    Option<String>,
    bool,
    i64,
    OffsetDateTime,
);

fn provider_view(r: ProviderRow) -> ProviderView {
    ProviderView {
        id: r.0,
        kind: r.1,
        name: r.2,
        endpoint: r.3,
        api_version: r.4,
        enabled: r.5,
        key_set: true,
        model_count: r.6,
        updated_at: r.7,
    }
}

/// Every provider.
///
/// # Errors
/// `Forbidden` without `admin.ai.read`; database errors.
pub async fn list_providers(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<Vec<ProviderView>, AdminError> {
    access.require(AdminPermission::AiRead)?;
    let rows: Vec<ProviderRow> = sqlx::query_as(
        "SELECT p.id, p.kind, p.name, p.endpoint, p.api_version, p.enabled,
                (SELECT count(*) FROM ai_models m WHERE m.provider_id = p.id), p.updated_at
           FROM ai_providers p ORDER BY p.created_at",
    )
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(provider_view).collect())
}

/// One provider.
///
/// # Errors
/// `Forbidden`, `NotFound`; database errors.
pub async fn get_provider(
    conn: &mut PgConnection,
    access: &PlatformAccess,
    id: Uuid,
) -> Result<ProviderView, AdminError> {
    access.require(AdminPermission::AiRead)?;
    let row: Option<ProviderRow> = sqlx::query_as(
        "SELECT p.id, p.kind, p.name, p.endpoint, p.api_version, p.enabled,
                (SELECT count(*) FROM ai_models m WHERE m.provider_id = p.id), p.updated_at
           FROM ai_providers p WHERE p.id = $1",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?;
    row.map(provider_view).ok_or(AdminError::NotFound)
}

/// Saves a new provider. The key is sealed, bound to the provider's id.
///
/// # Errors
/// `Forbidden` without `admin.ai.manage`; `Validation` for `kind`, `name`,
/// `endpoint`, `api_version` or `api_key`; database errors.
pub async fn create_provider(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    secrets: &SecretBox,
    policy: EndpointPolicy,
    input: &ProviderInput,
    meta: &RequestMeta,
) -> Result<Uuid, AdminError> {
    access.require(AdminPermission::AiManage)?;
    let name = check_name(&input.name)?;
    let (endpoint, api_version) = check_endpoint(
        &input.kind,
        &input.endpoint,
        input.api_version.as_deref(),
        policy,
    )?;
    let key = check_key(&input.api_key)?;
    let id = Uuid::now_v7();
    let sealed = secrets
        .seal(key.as_bytes(), &key_context(id))
        .map_err(|_| invalid("api_key"))?;
    sqlx::query(
        "INSERT INTO ai_providers (id, kind, name, endpoint, api_version, key_sealed, updated_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(&input.kind)
    .bind(&name)
    .bind(&endpoint)
    .bind(&api_version)
    .bind(sealed)
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "ai_provider.created",
        ("ai_provider", &id.to_string()),
        json!({ "kind": input.kind, "name": name, "endpoint": endpoint, "api_version": api_version }),
        meta,
    )
    .await?;
    Ok(id)
}

/// Changes a provider; a new key replaces the saved one.
///
/// # Errors
/// As [`create_provider`], plus `NotFound`.
pub async fn update_provider(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    secrets: &SecretBox,
    policy: EndpointPolicy,
    id: Uuid,
    change: &ProviderUpdate,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::AiManage)?;
    let name = check_name(&change.name)?;
    let new_key = match change.api_key.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(k) => Some(check_key(k)?),
    };
    let before: Option<(String, bool, String)> =
        sqlx::query_as("SELECT endpoint, enabled, kind FROM ai_providers WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?;
    let (old_endpoint, old_enabled, kind) = before.ok_or(AdminError::NotFound)?;
    let (endpoint, api_version) = check_endpoint(
        &kind,
        &change.endpoint,
        change.api_version.as_deref(),
        policy,
    )?;
    // A key is tied to its endpoint: moving to another resource needs the key
    // again, so a saved key is never sent to an address it wasn't made for.
    if endpoint != old_endpoint && new_key.is_none() {
        return Err(AdminError::Validation {
            field: "api_key",
            code: "required_for_new_endpoint",
        });
    }
    let sealed = match &new_key {
        Some(k) => Some(
            secrets
                .seal(k.as_bytes(), &key_context(id))
                .map_err(|_| invalid("api_key"))?,
        ),
        None => None,
    };
    sqlx::query(
        "UPDATE ai_providers SET name = $2, endpoint = $3, api_version = $4, enabled = $5,
                key_sealed = COALESCE($6, key_sealed), updated_at = now(), updated_by = $7
          WHERE id = $1",
    )
    .bind(id)
    .bind(&name)
    .bind(&endpoint)
    .bind(&api_version)
    .bind(change.enabled)
    .bind(sealed)
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "ai_provider.updated",
        ("ai_provider", &id.to_string()),
        json!({
            "name": name, "endpoint": endpoint, "api_version": api_version,
            "enabled": { "from": old_enabled, "to": change.enabled },
            "key_replaced": new_key.is_some(),
        }),
        meta,
    )
    .await?;
    Ok(())
}

// ---------- models ----------

/// A model, as staff see it, with the last 30 days of usage.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ModelView {
    pub id: Uuid,
    pub provider_id: Uuid,
    pub provider_name: String,
    pub provider_enabled: bool,
    pub deployment: String,
    pub name: String,
    pub enabled: bool,
    pub is_default: bool,
    /// US dollars per million input tokens, as a decimal string.
    pub input_price: String,
    /// US dollars per million output tokens, as a decimal string.
    pub output_price: String,
    pub max_output_tokens: i32,
    pub sort_order: i32,
    pub usage: UsageSummary,
    /// `chat` (agents' replies), `embedding` (knowledge search),
    /// `speech_to_text` (listening; price per 1M seconds of audio),
    /// `text_to_speech` (speaking; price per 1M characters) or `image`
    /// (pictures; price per 1,000 pictures). On Azure Speech the deployment
    /// is the language (`bn-IN`) or voice name (`bn-BD-NabanitaNeural`).
    pub kind: String,
    /// Answers instead when this model is busy or unreachable.
    pub fallback_model_id: Option<Uuid>,
    /// The voice a speaking model on Azure OpenAI reads with (`coral`, …),
    /// or a realtime model talks with (`marin`, …).
    pub voice: Option<String>,
    /// Realtime models: US dollars per million audio tokens heard.
    pub audio_input_price: String,
    /// Realtime models: US dollars per million audio tokens spoken.
    pub audio_output_price: String,
}

/// Totals for the last 30 days.
#[derive(Clone, Debug, Default, Serialize, Deserialize, ToSchema)]
pub struct UsageSummary {
    pub calls: i64,
    pub errors: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    /// US dollars, as a decimal string.
    pub cost_usd: String,
}

/// A model's settings, for create and update.
#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct ModelInput {
    /// Required on create; ignored on update (a deployment name can't change).
    #[serde(default)]
    pub provider_id: Option<Uuid>,
    #[serde(default)]
    pub deployment: Option<String>,
    pub name: String,
    pub enabled: bool,
    pub is_default: bool,
    /// Decimal string, US dollars per million tokens.
    pub input_price: String,
    pub output_price: String,
    pub max_output_tokens: i32,
    #[serde(default)]
    pub sort_order: i32,
    /// `chat`, `embedding`, `speech_to_text` or `text_to_speech` (the last
    /// two on an `azure_speech` provider). Set on create; ignored on update.
    #[serde(default = "chat_kind")]
    pub kind: String,
    /// A model of the same kind that answers when this one is busy or
    /// unreachable.
    #[serde(default)]
    pub fallback_model_id: Option<Uuid>,
    /// Speaking models on Azure OpenAI: one of the provider's voices
    /// (`alloy`, `coral`, `nova`, …; empty for `coral`). Realtime models:
    /// a realtime voice (`marin`, `cedar`, …; empty for `marin`).
    #[serde(default)]
    pub voice: Option<String>,
    /// Realtime models: US dollars per million audio tokens heard (decimal
    /// string; the text prices are `input_price` and `output_price`).
    #[serde(default)]
    pub audio_input_price: Option<String>,
    /// Realtime models: US dollars per million audio tokens spoken.
    #[serde(default)]
    pub audio_output_price: Option<String>,
}

fn chat_kind() -> String {
    "chat".to_owned()
}

fn check_price(field: &'static str, v: &str) -> Result<String, AdminError> {
    let v = v.trim();
    let (int, frac) = v.split_once('.').unwrap_or((v, ""));
    let ok = !int.is_empty()
        && int.len() <= 6
        && frac.len() <= 6
        && int.bytes().all(|b| b.is_ascii_digit())
        && frac.bytes().all(|b| b.is_ascii_digit());
    if ok {
        Ok(v.to_owned())
    } else {
        Err(invalid(field))
    }
}

fn check_deployment(v: &str) -> Result<String, AdminError> {
    let v = v.trim();
    let ok = !v.is_empty()
        && v.len() <= 64
        && v.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if ok {
        Ok(v.to_owned())
    } else {
        Err(invalid("deployment"))
    }
}

/// A speaking model on Azure OpenAI may name one of its voices; no other
/// model has one.
fn check_voice(
    provider_kind: &str,
    model_kind: &str,
    voice: Option<&str>,
) -> Result<Option<String>, AdminError> {
    let voice = voice.map(str::trim).filter(|v| !v.is_empty());
    match voice {
        None => Ok(None),
        Some(v) if provider_kind == "azure_openai" && model_kind == "text_to_speech" => {
            ai::media::VOICES
                .iter()
                .find(|x| x.eq_ignore_ascii_case(v))
                .map(|x| Some((*x).to_owned()))
                .ok_or_else(|| invalid("voice"))
        }
        Some(v) if provider_kind == "azure_openai" && model_kind == "realtime" => {
            ai::realtime::VOICES
                .iter()
                .find(|x| x.eq_ignore_ascii_case(v))
                .map(|x| Some((*x).to_owned()))
                .ok_or_else(|| invalid("voice"))
        }
        Some(_) => Err(invalid("voice")),
    }
}

struct CheckedModel {
    name: String,
    input_price: String,
    output_price: String,
    audio_input_price: String,
    audio_output_price: String,
}

fn optional_price(field: &'static str, v: Option<&String>) -> Result<String, AdminError> {
    match v.map(|p| p.trim()).filter(|p| !p.is_empty()) {
        Some(p) => check_price(field, p),
        None => Ok("0".to_owned()),
    }
}

fn check_model(input: &ModelInput) -> Result<CheckedModel, AdminError> {
    if !(16..=128_000).contains(&input.max_output_tokens) {
        return Err(invalid("max_output_tokens"));
    }
    if input.is_default && !input.enabled {
        return Err(AdminError::Validation {
            field: "is_default",
            code: "disabled",
        });
    }
    Ok(CheckedModel {
        name: check_name(&input.name)?,
        input_price: check_price("input_price", &input.input_price)?,
        output_price: check_price("output_price", &input.output_price)?,
        audio_input_price: optional_price("audio_input_price", input.audio_input_price.as_ref())?,
        audio_output_price: optional_price(
            "audio_output_price",
            input.audio_output_price.as_ref(),
        )?,
    })
}

fn model_view(r: &sqlx::postgres::PgRow) -> Result<ModelView, sqlx::Error> {
    use sqlx::Row as _;
    Ok(ModelView {
        id: r.try_get(0)?,
        provider_id: r.try_get(1)?,
        provider_name: r.try_get(2)?,
        provider_enabled: r.try_get(3)?,
        deployment: r.try_get(4)?,
        name: r.try_get(5)?,
        enabled: r.try_get(6)?,
        is_default: r.try_get(7)?,
        input_price: r.try_get(8)?,
        output_price: r.try_get(9)?,
        max_output_tokens: r.try_get(10)?,
        sort_order: r.try_get(11)?,
        usage: UsageSummary {
            calls: r.try_get(12)?,
            errors: r.try_get(13)?,
            input_tokens: r.try_get(14)?,
            output_tokens: r.try_get(15)?,
            cost_usd: r.try_get(16)?,
        },
        kind: r.try_get(17)?,
        fallback_model_id: r.try_get(18)?,
        voice: r.try_get(19)?,
        audio_input_price: r.try_get(20)?,
        audio_output_price: r.try_get(21)?,
    })
}

macro_rules! model_select {
    ($tail:literal) => {
        concat!(
            "SELECT m.id, m.provider_id, p.name, p.enabled, m.deployment, m.name, m.enabled,
                    m.is_default, trim_scale(m.input_price)::text, trim_scale(m.output_price)::text,
                    m.max_output_tokens, m.sort_order,
                    count(u.id), count(u.id) FILTER (WHERE u.status = 'error'),
                    coalesce(sum(u.input_tokens), 0)::bigint, coalesce(sum(u.output_tokens), 0)::bigint,
                    trim_scale(coalesce(sum(u.cost_usd), 0))::text, m.kind, m.fallback_model_id,
                    m.voice, trim_scale(m.audio_input_price)::text,
                    trim_scale(m.audio_output_price)::text
               FROM ai_models m
               JOIN ai_providers p ON p.id = m.provider_id
               LEFT JOIN ai_usage u ON u.model_id = m.id AND u.created_at > now() - interval '30 days' ",
            $tail
        )
    };
}

/// Every model, default first, then by order.
///
/// # Errors
/// `Forbidden` without `admin.ai.read`; database errors.
pub async fn list_models(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<Vec<ModelView>, AdminError> {
    access.require(AdminPermission::AiRead)?;
    let rows = sqlx::query(model_select!(
        "GROUP BY m.id, p.id ORDER BY m.kind, m.is_default DESC, m.sort_order, m.name"
    ))
    .fetch_all(conn)
    .await?;
    Ok(rows.iter().map(model_view).collect::<Result<_, _>>()?)
}

/// One model.
///
/// # Errors
/// `Forbidden`, `NotFound`; database errors.
pub async fn get_model(
    conn: &mut PgConnection,
    access: &PlatformAccess,
    id: Uuid,
) -> Result<ModelView, AdminError> {
    access.require(AdminPermission::AiRead)?;
    let row = sqlx::query(model_select!("WHERE m.id = $1 GROUP BY m.id, p.id"))
        .bind(id)
        .fetch_optional(conn)
        .await?;
    Ok(model_view(&row.ok_or(AdminError::NotFound)?)?)
}

/// A fallback is another model of the same kind.
async fn check_fallback(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    kind: &str,
    fallback: Option<Uuid>,
) -> Result<(), AdminError> {
    let Some(f) = fallback else {
        return Ok(());
    };
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM ai_models WHERE id = $1 AND id <> $2 AND kind = $3)",
    )
    .bind(f)
    .bind(id)
    .bind(kind)
    .fetch_one(&mut **tx)
    .await?;
    if ok {
        Ok(())
    } else {
        Err(invalid("fallback_model_id"))
    }
}

/// Each kind of model has its own default.
async fn clear_default(
    tx: &mut Transaction<'_, Postgres>,
    except: Uuid,
    kind: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE ai_models SET is_default = false WHERE is_default AND id <> $1 AND kind = $2",
    )
    .bind(except)
    .bind(kind)
    .execute(&mut **tx)
    .await
    .map(|_| ())
}

/// Adds a deployment as a model. Making it the default moves the default.
///
/// # Errors
/// `Forbidden` without `admin.ai.manage`; `Validation`; `Conflict`
/// (`deployment_taken`) when the provider already has it; database errors.
pub async fn create_model(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    input: &ModelInput,
    meta: &RequestMeta,
) -> Result<Uuid, AdminError> {
    access.require(AdminPermission::AiManage)?;
    let checked = check_model(input)?;
    let provider_id = input.provider_id.ok_or_else(|| invalid("provider_id"))?;
    if !matches!(
        input.kind.as_str(),
        "chat" | "embedding" | "speech_to_text" | "text_to_speech" | "image" | "realtime"
    ) {
        return Err(invalid("kind"));
    }
    let deployment = check_deployment(input.deployment.as_deref().unwrap_or_default())?;
    let provider_kind: Option<String> =
        sqlx::query_scalar("SELECT kind FROM ai_providers WHERE id = $1")
            .bind(provider_id)
            .fetch_optional(&mut **tx)
            .await?;
    let provider_kind = provider_kind.ok_or_else(|| invalid("provider_id"))?;
    // A speech resource can't answer chat, and a chat resource can't speak.
    if !kind_fits(&provider_kind, &input.kind) {
        return Err(AdminError::Validation {
            field: "kind",
            code: "provider_kind",
        });
    }
    let voice = check_voice(&provider_kind, &input.kind, input.voice.as_deref())?;
    let taken: Option<bool> =
        sqlx::query_scalar("SELECT true FROM ai_models WHERE provider_id = $1 AND deployment = $2")
            .bind(provider_id)
            .bind(&deployment)
            .fetch_optional(&mut **tx)
            .await?;
    if taken.is_some() {
        return Err(AdminError::Conflict("deployment_taken"));
    }
    let id = Uuid::now_v7();
    check_fallback(tx, id, &input.kind, input.fallback_model_id).await?;
    if input.is_default {
        clear_default(tx, id, &input.kind).await?;
    }
    sqlx::query(
        "INSERT INTO ai_models (id, provider_id, deployment, name, enabled, is_default,
                                input_price, output_price, max_output_tokens, sort_order, updated_by,
                                kind, fallback_model_id, voice, audio_input_price, audio_output_price)
         VALUES ($1, $2, $3, $4, $5, $6, $7::numeric, $8::numeric, $9, $10, $11, $12, $13, $14,
                 $15::numeric, $16::numeric)",
    )
    .bind(id)
    .bind(provider_id)
    .bind(&deployment)
    .bind(&checked.name)
    .bind(input.enabled)
    .bind(input.is_default)
    .bind(&checked.input_price)
    .bind(&checked.output_price)
    .bind(input.max_output_tokens)
    .bind(input.sort_order)
    .bind(access.user_id)
    .bind(&input.kind)
    .bind(input.fallback_model_id)
    .bind(&voice)
    .bind(&checked.audio_input_price)
    .bind(&checked.audio_output_price)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "ai_model.created",
        ("ai_model", &id.to_string()),
        json!({
            "provider_id": provider_id, "deployment": deployment, "name": checked.name,
            "kind": input.kind, "voice": voice,
            "enabled": input.enabled, "is_default": input.is_default,
            "input_price": checked.input_price, "output_price": checked.output_price,
            "audio_input_price": checked.audio_input_price,
            "audio_output_price": checked.audio_output_price,
            "max_output_tokens": input.max_output_tokens,
            "fallback_model_id": input.fallback_model_id,
        }),
        meta,
    )
    .await?;
    Ok(id)
}

/// Changes a model's settings (not its provider or deployment).
///
/// # Errors
/// As [`create_model`], plus `NotFound`.
pub async fn update_model(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    id: Uuid,
    input: &ModelInput,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::AiManage)?;
    let checked = check_model(input)?;
    let before: Option<(bool, bool, String, String, String, String)> = sqlx::query_as(
        "SELECT m.enabled, m.is_default, trim_scale(m.input_price)::text,
                trim_scale(m.output_price)::text, m.kind, p.kind
           FROM ai_models m JOIN ai_providers p ON p.id = m.provider_id
          WHERE m.id = $1 FOR UPDATE OF m",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?;
    let before = before.ok_or(AdminError::NotFound)?;
    let voice = check_voice(&before.5, &before.4, input.voice.as_deref())?;
    check_fallback(tx, id, &before.4, input.fallback_model_id).await?;
    if input.is_default {
        clear_default(tx, id, &before.4).await?;
    }
    sqlx::query(
        "UPDATE ai_models SET name = $2, enabled = $3, is_default = $4, input_price = $5::numeric,
                output_price = $6::numeric, max_output_tokens = $7, sort_order = $8,
                updated_at = now(), updated_by = $9, fallback_model_id = $10, voice = $11,
                audio_input_price = $12::numeric, audio_output_price = $13::numeric
          WHERE id = $1",
    )
    .bind(id)
    .bind(&checked.name)
    .bind(input.enabled)
    .bind(input.is_default)
    .bind(&checked.input_price)
    .bind(&checked.output_price)
    .bind(input.max_output_tokens)
    .bind(input.sort_order)
    .bind(access.user_id)
    .bind(input.fallback_model_id)
    .bind(&voice)
    .bind(&checked.audio_input_price)
    .bind(&checked.audio_output_price)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "ai_model.updated",
        ("ai_model", &id.to_string()),
        json!({
            "name": checked.name,
            "enabled": { "from": before.0, "to": input.enabled },
            "is_default": { "from": before.1, "to": input.is_default },
            "input_price": { "from": before.2, "to": checked.input_price },
            "output_price": { "from": before.3, "to": checked.output_price },
            "max_output_tokens": input.max_output_tokens,
            "fallback_model_id": input.fallback_model_id,
            "voice": voice,
            "audio_input_price": checked.audio_input_price,
            "audio_output_price": checked.audio_output_price,
        }),
        meta,
    )
    .await?;
    Ok(())
}

// ---------- test ----------

/// Everything needed to call a model, with the key opened.
#[derive(Debug)]
pub struct ModelTarget {
    pub model_id: Uuid,
    pub deployment: String,
    pub client: ai::azure::AzureOpenAi,
    /// `chat`, `embedding`, `speech_to_text` or `text_to_speech`.
    pub kind: String,
}

type TargetRow = (
    Uuid,
    String,
    String,
    Option<String>,
    Vec<u8>,
    String,
    String,
);

type RuntimeRow = (
    Uuid,
    Uuid,
    String,
    String,
    i32,
    String,
    Option<String>,
    Vec<u8>,
    String,
);

/// A switched-on model, with its provider opened, for an agent's reply.
#[derive(Debug)]
pub struct RuntimeTarget {
    pub target: ModelTarget,
    pub name: String,
    pub max_output_tokens: u32,
}

/// Loads a switched-on model (or the default model when `model_id` is
/// `None`) and opens its provider's key, so the customer side can call it.
/// There is no staff check: the caller has already authorized the customer
/// for the agent, and the key never leaves the server. `None` when there is
/// no such switched-on model.
///
/// # Errors
/// `Conflict` (`key_unreadable`); database errors.
pub async fn runtime_target(
    conn: &mut PgConnection,
    secrets: &SecretBox,
    model_id: Option<Uuid>,
) -> Result<Option<RuntimeTarget>, AdminError> {
    let row: Option<RuntimeRow> = sqlx::query_as(
        "SELECT m.id, p.id, m.deployment, m.name, m.max_output_tokens,
                    p.endpoint, p.api_version, p.key_sealed, p.kind
               FROM ai_models m JOIN ai_providers p ON p.id = m.provider_id
              WHERE m.enabled AND p.enabled AND m.kind = 'chat'
                AND (m.id = $1 OR ($1 IS NULL AND m.is_default))",
    )
    .bind(model_id)
    .fetch_optional(conn)
    .await?;
    open_runtime(row, secrets)
}

/// The switched-on fallback of a chat model, opened like
/// [`runtime_target`]. `None` when it has none (or it is switched off).
///
/// # Errors
/// `Conflict` (`key_unreadable`); database errors.
pub async fn fallback_target(
    conn: &mut PgConnection,
    secrets: &SecretBox,
    model_id: Uuid,
) -> Result<Option<RuntimeTarget>, AdminError> {
    let row: Option<RuntimeRow> = sqlx::query_as(
        "SELECT f.id, p.id, f.deployment, f.name, f.max_output_tokens,
                p.endpoint, p.api_version, p.key_sealed, p.kind
           FROM ai_models m
           JOIN ai_models f ON f.id = m.fallback_model_id
           JOIN ai_providers p ON p.id = f.provider_id
          WHERE m.id = $1 AND f.enabled AND p.enabled AND f.kind = 'chat'",
    )
    .bind(model_id)
    .fetch_optional(conn)
    .await?;
    open_runtime(row, secrets)
}

fn open_runtime(
    row: Option<RuntimeRow>,
    secrets: &SecretBox,
) -> Result<Option<RuntimeTarget>, AdminError> {
    let Some((model_id, provider_id, deployment, name, max, endpoint, api_version, sealed, pkind)) =
        row
    else {
        return Ok(None);
    };
    let key = secrets
        .open(&sealed, &key_context(provider_id))
        .ok()
        .and_then(|k| String::from_utf8(k).ok())
        .ok_or(AdminError::Conflict("key_unreadable"))?;
    Ok(Some(RuntimeTarget {
        target: ModelTarget {
            model_id,
            deployment,
            client: ai::azure::AzureOpenAi {
                endpoint,
                api_key: key,
                api_version,
                flavor: ai::azure::Flavor::of(&pkind),
            },
            kind: "chat".to_owned(),
        },
        name,
        max_output_tokens: u32::try_from(max).unwrap_or(4000),
    }))
}

/// Loads a model's provider and opens its key, for a test call. Works for
/// switched-off models and providers too, so staff can check them first.
///
/// # Errors
/// `Forbidden` without `admin.ai.manage`; `NotFound`; `Conflict`
/// (`key_unreadable`) when the key can't be opened (master key changed).
pub async fn target_for_test(
    conn: &mut PgConnection,
    access: &PlatformAccess,
    secrets: &SecretBox,
    model_id: Uuid,
) -> Result<ModelTarget, AdminError> {
    access.require(AdminPermission::AiManage)?;
    let row: Option<TargetRow> = sqlx::query_as(
        "SELECT p.id, m.deployment, p.endpoint, p.api_version, p.key_sealed, m.kind, p.kind
           FROM ai_models m JOIN ai_providers p ON p.id = m.provider_id
          WHERE m.id = $1",
    )
    .bind(model_id)
    .fetch_optional(conn)
    .await?;
    let (provider_id, deployment, endpoint, api_version, sealed, kind, pkind) =
        row.ok_or(AdminError::NotFound)?;
    let key = secrets
        .open(&sealed, &key_context(provider_id))
        .ok()
        .and_then(|k| String::from_utf8(k).ok())
        .ok_or(AdminError::Conflict("key_unreadable"))?;
    Ok(ModelTarget {
        model_id,
        deployment,
        client: ai::azure::AzureOpenAi {
            endpoint,
            api_key: key,
            api_version,
            flavor: ai::azure::Flavor::of(&pkind),
        },
        kind,
    })
}

/// The switched-on default embedding model, with its provider's key opened,
/// for knowledge search. `None` when there is none (search then uses words
/// alone). No staff check: the key never leaves the server.
///
/// # Errors
/// `Conflict` (`key_unreadable`); database errors.
pub async fn embedding_target(
    conn: &mut PgConnection,
    secrets: &SecretBox,
) -> Result<Option<ModelTarget>, AdminError> {
    let row: Option<TargetRow> = sqlx::query_as(
        "SELECT p.id, m.deployment, p.endpoint, p.api_version, p.key_sealed, m.id::text, p.kind
           FROM ai_models m JOIN ai_providers p ON p.id = m.provider_id
          WHERE m.kind = 'embedding' AND m.is_default AND m.enabled AND p.enabled",
    )
    .fetch_optional(conn)
    .await?;
    let Some((provider_id, deployment, endpoint, api_version, sealed, model_id, pkind)) = row
    else {
        return Ok(None);
    };
    let model_id = Uuid::parse_str(&model_id).map_err(|_| AdminError::NotFound)?;
    let key = secrets
        .open(&sealed, &key_context(provider_id))
        .ok()
        .and_then(|k| String::from_utf8(k).ok())
        .ok_or(AdminError::Conflict("key_unreadable"))?;
    Ok(Some(ModelTarget {
        model_id,
        deployment,
        client: ai::azure::AzureOpenAi {
            endpoint,
            api_key: key,
            api_version,
            flavor: ai::azure::Flavor::of(&pkind),
        },
        kind: "embedding".to_owned(),
    }))
}

/// How a listening, speaking or picture model is reached.
#[derive(Clone, Debug)]
pub enum MediaClient {
    /// Azure Speech: the deployment is the language or voice name.
    Speech(ai::speech::AzureSpeech),
    /// Azure OpenAI: the deployment is a model (`gpt-4o-mini-tts`, …).
    OpenAi(ai::azure::AzureOpenAi),
}

/// A switched-on listening (`speech_to_text`), speaking (`text_to_speech`)
/// or picture (`image`) model, with its provider's key opened.
#[derive(Clone, Debug)]
pub struct MediaTarget {
    pub model_id: Uuid,
    pub name: String,
    pub deployment: String,
    /// Azure OpenAI speaking models: the voice.
    pub voice: Option<String>,
    pub client: MediaClient,
}

impl MediaTarget {
    /// What was said in a 16 kHz mono WAV recording. `language` (`bn`,
    /// `en`) helps Azure OpenAI; Azure Speech hears its model's language.
    ///
    /// # Errors
    /// See [`ai::AiError`].
    pub async fn transcribe(
        &self,
        http: &ai::HttpClient,
        language: Option<&str>,
        wav: Vec<u8>,
    ) -> Result<String, ai::AiError> {
        match &self.client {
            MediaClient::Speech(c) => c.transcribe(http, &self.deployment, wav).await,
            MediaClient::OpenAi(c) => c.transcribe(http, &self.deployment, language, wav).await,
        }
    }

    /// `text` read aloud, as MP3.
    ///
    /// # Errors
    /// See [`ai::AiError`].
    pub async fn speak(&self, http: &ai::HttpClient, text: &str) -> Result<Vec<u8>, ai::AiError> {
        match &self.client {
            MediaClient::Speech(c) => c.synthesize(http, &self.deployment, text).await,
            MediaClient::OpenAi(c) => {
                let voice = ai::media::voice_or_default(self.voice.as_deref());
                c.speak(http, &self.deployment, voice, text).await
            }
        }
    }

    /// A picture (PNG) drawn from `prompt`.
    ///
    /// # Errors
    /// See [`ai::AiError`]; `Rejected` for a model that can't draw.
    pub async fn draw(
        &self,
        http: &ai::HttpClient,
        prompt: &str,
        size: &str,
    ) -> Result<Vec<u8>, ai::AiError> {
        match &self.client {
            MediaClient::OpenAi(c) => c.draw(http, &self.deployment, prompt, size).await,
            MediaClient::Speech(_) => Err(ai::AiError::Rejected {
                code: "not_a_picture_model".to_owned(),
            }),
        }
    }
}

type MediaRow = (
    Uuid,
    String,
    String,
    Option<String>,
    Uuid,
    String,
    String,
    Option<String>,
    Vec<u8>,
);

fn open_media(row: MediaRow, secrets: &SecretBox) -> Result<MediaTarget, AdminError> {
    let (
        model_id,
        name,
        deployment,
        voice,
        provider_id,
        provider_kind,
        endpoint,
        api_version,
        sealed,
    ) = row;
    let key = secrets
        .open(&sealed, &key_context(provider_id))
        .ok()
        .and_then(|k| String::from_utf8(k).ok())
        .ok_or(AdminError::Conflict("key_unreadable"))?;
    let client = if provider_kind == "azure_speech" {
        MediaClient::Speech(ai::speech::AzureSpeech {
            endpoint,
            api_key: key,
        })
    } else {
        MediaClient::OpenAi(ai::azure::AzureOpenAi {
            endpoint,
            api_key: key,
            api_version,
            flavor: ai::azure::Flavor::Azure,
        })
    };
    Ok(MediaTarget {
        model_id,
        name,
        deployment,
        voice,
        client,
    })
}

/// The switched-on model of `kind` (`speech_to_text`, `text_to_speech`,
/// `image`) to use: `model_id` when given (and switched on); otherwise, for
/// `language` (`bn`, `en`), an Azure Speech model whose deployment starts
/// with it, then the default, then the first. `None` when there is none.
/// No staff check: the key never leaves the server.
///
/// # Errors
/// `Conflict` (`key_unreadable`); database errors.
pub async fn media_target(
    conn: &mut PgConnection,
    secrets: &SecretBox,
    kind: &str,
    language: Option<&str>,
    model_id: Option<Uuid>,
) -> Result<Option<MediaTarget>, AdminError> {
    let row: Option<MediaRow> = sqlx::query_as(
        "SELECT m.id, m.name, m.deployment, m.voice, p.id, p.kind, p.endpoint, p.api_version,
                p.key_sealed
           FROM ai_models m JOIN ai_providers p ON p.id = m.provider_id
          WHERE m.enabled AND p.enabled AND m.kind = $1 AND ($3::uuid IS NULL OR m.id = $3)
          ORDER BY (p.kind = 'azure_speech' AND lower(split_part(m.deployment, '-', 1)) = $2) DESC,
                   m.is_default DESC, m.sort_order, m.name
          LIMIT 1",
    )
    .bind(kind)
    .bind(language.unwrap_or(""))
    .bind(model_id)
    .fetch_optional(conn)
    .await?;
    row.map(|r| open_media(r, secrets)).transpose()
}

/// A listening, speaking or picture model for a test call (switched off
/// too); `None` for other kinds.
///
/// # Errors
/// `Forbidden` without `admin.ai.manage`; `Conflict` (`key_unreadable`);
/// database errors.
pub async fn media_for_test(
    conn: &mut PgConnection,
    access: &PlatformAccess,
    secrets: &SecretBox,
    model_id: Uuid,
) -> Result<Option<MediaTarget>, AdminError> {
    access.require(AdminPermission::AiManage)?;
    let row: Option<MediaRow> = sqlx::query_as(
        "SELECT m.id, m.name, m.deployment, m.voice, p.id, p.kind, p.endpoint, p.api_version,
                p.key_sealed
           FROM ai_models m JOIN ai_providers p ON p.id = m.provider_id
          WHERE m.id = $1 AND m.kind IN ('speech_to_text', 'text_to_speech', 'image')",
    )
    .bind(model_id)
    .fetch_optional(conn)
    .await?;
    row.map(|r| open_media(r, secrets)).transpose()
}

/// A switched-on realtime voice model, with its provider's key opened.
#[derive(Clone, Debug)]
pub struct RealtimeTarget {
    pub model_id: Uuid,
    pub name: String,
    pub deployment: String,
    pub voice: String,
    pub client: ai::azure::AzureOpenAi,
    /// A switched-on listening model on the same resource, so what the
    /// person says is written down too.
    pub transcribe_deployment: Option<String>,
}

type RealtimeRow = (
    Uuid,
    String,
    String,
    Option<String>,
    Uuid,
    String,
    Option<String>,
    Vec<u8>,
    Option<String>,
);

/// The realtime model to use: `model_id` when given (and switched on),
/// otherwise the default, then the first. `None` when there is none. No
/// staff check: the key never leaves the server.
///
/// # Errors
/// `Conflict` (`key_unreadable`); database errors.
pub async fn realtime_target(
    conn: &mut PgConnection,
    secrets: &SecretBox,
    model_id: Option<Uuid>,
) -> Result<Option<RealtimeTarget>, AdminError> {
    let row: Option<RealtimeRow> = sqlx::query_as(
        "SELECT m.id, m.name, m.deployment, m.voice, p.id, p.endpoint, p.api_version, p.key_sealed,
                (SELECT t.deployment FROM ai_models t
                  WHERE t.provider_id = p.id AND t.enabled AND t.kind = 'speech_to_text'
                  ORDER BY t.is_default DESC, t.sort_order, t.name LIMIT 1)
           FROM ai_models m JOIN ai_providers p ON p.id = m.provider_id
          WHERE m.enabled AND p.enabled AND m.kind = 'realtime' AND p.kind = 'azure_openai'
            AND ($1::uuid IS NULL OR m.id = $1)
          ORDER BY m.is_default DESC, m.sort_order, m.name
          LIMIT 1",
    )
    .bind(model_id)
    .fetch_optional(conn)
    .await?;
    let Some((id, name, deployment, voice, provider_id, endpoint, api_version, sealed, transcribe)) =
        row
    else {
        return Ok(None);
    };
    let key = secrets
        .open(&sealed, &key_context(provider_id))
        .ok()
        .and_then(|k| String::from_utf8(k).ok())
        .ok_or(AdminError::Conflict("key_unreadable"))?;
    Ok(Some(RealtimeTarget {
        model_id: id,
        name,
        deployment,
        voice: ai::realtime::voice_or_default(voice.as_deref()).to_owned(),
        client: ai::azure::AzureOpenAi {
            endpoint,
            api_key: key,
            api_version,
            flavor: ai::azure::Flavor::Azure,
        },
        transcribe_deployment: transcribe,
    }))
}

/// Which voice features are set up: (listening, speaking).
///
/// # Errors
/// Database errors.
pub async fn speech_available(conn: &mut PgConnection) -> Result<(bool, bool), AdminError> {
    Ok(sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM ai_models m JOIN ai_providers p ON p.id = m.provider_id
                         WHERE m.enabled AND p.enabled AND m.kind = 'speech_to_text'),
                EXISTS (SELECT 1 FROM ai_models m JOIN ai_providers p ON p.id = m.provider_id
                         WHERE m.enabled AND p.enabled AND m.kind = 'text_to_speech')",
    )
    .fetch_one(conn)
    .await?)
}

/// The outcome of a test call.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ModelTestResult {
    pub ok: bool,
    /// The model's reply, shortened. Empty on failure.
    pub reply: String,
    /// On failure: `key_rejected`, `deployment_not_found`, `rate_limited`,
    /// `rejected`, `unavailable` or `bad_response`.
    pub error: Option<String>,
    /// The provider's own code, when it refused the request.
    pub provider_code: Option<String>,
    pub input_tokens: u32,
    pub output_tokens: u32,
    pub latency_ms: u32,
    /// US dollars, as a decimal string.
    pub cost_usd: String,
}

/// Records a test call's usage and audit entry, and builds the result.
///
/// # Errors
/// Database errors.
pub async fn record_test(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    model_id: Uuid,
    outcome: &Result<ai::Completion, ai::AiError>,
    latency_ms: u32,
    meta: &RequestMeta,
) -> Result<ModelTestResult, AdminError> {
    let tokens = outcome.as_ref().map(|c| c.usage).unwrap_or_default();
    let error = outcome.as_ref().err().map(ai::AiError::code);
    let cost = ai::usage::record(
        tx,
        &ai::usage::UsageRecord {
            model_id,
            tenant_id: None,
            workspace_id: None,
            user_id: Some(access.user_id),
            purpose: ai::usage::Purpose::Test,
            tokens,
            latency_ms,
            error,
        },
    )
    .await?;
    let provider_code = match outcome {
        Err(ai::AiError::Rejected { code }) => Some(code.clone()),
        _ => None,
    };
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "ai_model.tested",
        ("ai_model", &model_id.to_string()),
        json!({ "ok": error.is_none(), "error": error, "provider_code": provider_code, "latency_ms": latency_ms }),
        meta,
    )
    .await?;
    let reply = outcome
        .as_ref()
        .map(|c| c.text.chars().take(500).collect())
        .unwrap_or_default();
    Ok(ModelTestResult {
        ok: error.is_none(),
        reply,
        error: error.map(str::to_owned),
        provider_code,
        input_tokens: tokens.input_tokens,
        output_tokens: tokens.output_tokens,
        latency_ms,
        cost_usd: cost,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_prices_versions_and_deployments() {
        assert!(check_price("p", "0.25").is_ok());
        assert!(check_price("p", "2").is_ok());
        for bad in ["", "-1", "1.1234567", "1e3", "abc", ".5", "1234567"] {
            assert!(check_price("p", bad).is_err(), "{bad}");
        }
        assert_eq!(check_api_version(Some("")).ok(), Some(None));
        assert!(check_api_version(Some("2025-04-01-preview")).is_ok());
        assert!(check_api_version(Some("2024-10-21")).is_ok());
        assert!(check_api_version(Some("2025-4-1")).is_err());
        assert!(check_api_version(Some("2025-04-01&x=1")).is_err());
        assert!(check_deployment("gpt-5-mini").is_ok());
        assert!(check_deployment("gpt/../x").is_err());
        assert!(check_deployment("-x").is_err());
        assert!(check_deployment("bn-BD-NabanitaNeural").is_ok());
    }

    #[test]
    fn provider_and_model_kinds() {
        let strict = EndpointPolicy::Strict;
        assert!(
            check_endpoint(
                "azure_speech",
                "https://eastus.api.cognitive.microsoft.com",
                None,
                strict
            )
            .is_ok()
        );
        assert!(
            check_endpoint(
                "azure_speech",
                "https://acme.openai.azure.com",
                None,
                strict
            )
            .is_err()
        );
        assert!(
            check_endpoint(
                "azure_speech",
                "https://eastus.api.cognitive.microsoft.com",
                Some("2024-10-21"),
                strict
            )
            .is_err()
        );
        assert!(
            check_endpoint(
                "azure_openai",
                "https://eastus.api.cognitive.microsoft.com",
                None,
                strict
            )
            .is_err()
        );
        assert!(check_endpoint("other", "https://acme.openai.azure.com", None, strict).is_err());
        assert!(kind_fits("azure_speech", "text_to_speech"));
        assert!(kind_fits("azure_openai", "embedding"));
        assert!(!kind_fits("azure_speech", "chat"));
        // Azure OpenAI also listens, speaks and draws; Azure Speech only listens and speaks.
        assert!(kind_fits("azure_openai", "speech_to_text"));
        assert!(kind_fits("azure_openai", "image"));
        assert!(!kind_fits("azure_speech", "image"));
        assert_eq!(
            check_voice("azure_openai", "text_to_speech", Some("Nova")).ok(),
            Some(Some("nova".to_owned()))
        );
        assert!(check_voice("azure_openai", "chat", Some("nova")).is_err());
        assert!(check_voice("azure_speech", "text_to_speech", Some("nova")).is_err());
        assert_eq!(
            check_voice("azure_speech", "text_to_speech", Some(" ")).ok(),
            Some(None)
        );
    }
}
