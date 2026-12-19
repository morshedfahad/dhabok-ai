//! Kotha ko (কথা কও): each member's own voice assistant in an organization.
//!
//! It talks with the person and does work for them with what they may
//! already do: start goals (the plan still waits for their confirmation),
//! say what is waiting, look up share prices, set price alerts and draw
//! pictures. It holds no history on the server; the page keeps the
//! conversation. Every reply and picture is recorded as AI usage (purposes
//! `assistant` and `image`) and charged to the organization in credits.

use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row as _};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::context;
use crate::error::TenancyError;
use crate::tenants::require_member;

/// A model a person may pick.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct KothaModel {
    pub id: Uuid,
    pub name: String,
    pub is_default: bool,
}

/// Models a person may pick for each part of Kotha ko, default first.
#[derive(Clone, Debug, Default, Serialize, Deserialize, ToSchema)]
pub struct KothaModels {
    /// Thinking and answering.
    pub chat: Vec<KothaModel>,
    /// Hearing what is said.
    pub listen: Vec<KothaModel>,
    /// Reading answers aloud.
    pub speak: Vec<KothaModel>,
    /// Drawing pictures.
    pub image: Vec<KothaModel>,
    /// Talking live (realtime voice models).
    #[serde(default)]
    pub live: Vec<KothaModel>,
}

/// The switched-on models of every kind Kotha ko uses.
///
/// # Errors
/// `NotFound` for non-members; database errors.
pub async fn models(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<KothaModels, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    require_member(&mut tx, tenant_id, actor).await?;
    let rows = sqlx::query(
        "SELECT m.id, m.name, m.is_default, m.kind
           FROM ai_models m JOIN ai_providers p ON p.id = m.provider_id
          WHERE m.enabled AND p.enabled
            AND m.kind IN ('chat', 'speech_to_text', 'text_to_speech', 'image', 'realtime')
          ORDER BY m.is_default DESC, m.sort_order, m.name",
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let mut out = KothaModels::default();
    for r in rows {
        let model = KothaModel {
            id: r.try_get("id")?,
            name: r.try_get("name")?,
            is_default: r.try_get("is_default")?,
        };
        let kind: String = r.try_get("kind")?;
        match kind.as_str() {
            "chat" => out.chat.push(model),
            "speech_to_text" => out.listen.push(model),
            "text_to_speech" => out.speak.push(model),
            "realtime" => out.live.push(model),
            _ => out.image.push(model),
        }
    }
    Ok(out)
}

/// One call to record.
#[derive(Clone, Copy, Debug)]
pub struct KothaUse<'a> {
    pub model_id: Uuid,
    /// `assistant` (a reply round), `image` (a picture) or `social`
    /// (writing a post or reply).
    pub purpose: &'a str,
    /// Tokens read, or 1,000 per picture.
    pub input_units: u32,
    /// Tokens written.
    pub output_units: u32,
    pub latency_ms: u32,
    /// `None` when it worked, otherwise the error code.
    pub error: Option<&'a str>,
}

/// Records a call and charges its cost to the organization.
///
/// # Errors
/// Database errors.
pub async fn record(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    use_: KothaUse<'_>,
) -> Result<(), TenancyError> {
    let purpose = if use_.purpose == "image" {
        "image"
    } else {
        "assistant"
    };
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let usage_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO ai_usage (id, model_id, tenant_id, user_id, purpose, input_tokens, output_tokens,
                               cost_usd, latency_ms, status, error_code)
         SELECT $1, m.id, $3, $4, $5, $6, $7,
                round(($6::numeric * m.input_price + $7::numeric * m.output_price) / 1000000, 8),
                $8, CASE WHEN $9::text IS NULL THEN 'ok' ELSE 'error' END, $9
           FROM ai_models m WHERE m.id = $2",
    )
    .bind(usage_id)
    .bind(use_.model_id)
    .bind(tenant_id)
    .bind(actor)
    .bind(purpose)
    .bind(i32::try_from(use_.input_units).unwrap_or(i32::MAX))
    .bind(i32::try_from(use_.output_units).unwrap_or(i32::MAX))
    .bind(i32::try_from(use_.latency_ms).unwrap_or(i32::MAX))
    .bind(use_.error)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO credit_entries (id, tenant_id, kind, amount, usage_id, user_id)
         SELECT $1, $2, 'usage', -c.amount, $3, $4
           FROM (SELECT round(u.cost_usd * (s.value->>'credits_per_usd')::numeric, 4) AS amount
                   FROM ai_usage u, platform_settings s
                  WHERE u.id = $3 AND s.key = 'credits' AND u.status = 'ok') c
          WHERE c.amount > 0",
    )
    .bind(Uuid::now_v7())
    .bind(tenant_id)
    .bind(usage_id)
    .bind(actor)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Tokens one live reply used (realtime models price text and audio apart).
#[derive(Clone, Copy, Debug, Default)]
pub struct LiveUse<'a> {
    pub model_id: Uuid,
    pub text_in: u32,
    pub audio_in: u32,
    pub text_out: u32,
    pub audio_out: u32,
    pub latency_ms: u32,
    /// `None` when it worked, otherwise the error code.
    pub error: Option<&'a str>,
}

fn units(n: u32) -> i64 {
    i64::from(n)
}

/// Records a live reply and charges its cost: text tokens at the model's
/// text prices, audio tokens at its audio prices.
///
/// # Errors
/// Database errors.
pub async fn record_live(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    use_: LiveUse<'_>,
) -> Result<(), TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let usage_id = Uuid::now_v7();
    let input = use_.text_in.saturating_add(use_.audio_in);
    let output = use_.text_out.saturating_add(use_.audio_out);
    sqlx::query(
        "INSERT INTO ai_usage (id, model_id, tenant_id, user_id, purpose, input_tokens, output_tokens,
                               cost_usd, latency_ms, status, error_code)
         SELECT $1, m.id, $3, $4, 'assistant', $5, $6,
                round(($7::numeric * m.input_price + $8::numeric * m.audio_input_price
                       + $9::numeric * m.output_price + $10::numeric * m.audio_output_price) / 1000000, 8),
                $11, CASE WHEN $12::text IS NULL THEN 'ok' ELSE 'error' END, $12
           FROM ai_models m WHERE m.id = $2",
    )
    .bind(usage_id)
    .bind(use_.model_id)
    .bind(tenant_id)
    .bind(actor)
    .bind(i32::try_from(input).unwrap_or(i32::MAX))
    .bind(i32::try_from(output).unwrap_or(i32::MAX))
    .bind(units(use_.text_in))
    .bind(units(use_.audio_in))
    .bind(units(use_.text_out))
    .bind(units(use_.audio_out))
    .bind(i32::try_from(use_.latency_ms).unwrap_or(i32::MAX))
    .bind(use_.error)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO credit_entries (id, tenant_id, kind, amount, usage_id, user_id)
         SELECT $1, $2, 'usage', -c.amount, $3, $4
           FROM (SELECT round(u.cost_usd * (s.value->>'credits_per_usd')::numeric, 4) AS amount
                   FROM ai_usage u, platform_settings s
                  WHERE u.id = $3 AND s.key = 'credits' AND u.status = 'ok') c
          WHERE c.amount > 0",
    )
    .bind(Uuid::now_v7())
    .bind(tenant_id)
    .bind(usage_id)
    .bind(actor)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}
