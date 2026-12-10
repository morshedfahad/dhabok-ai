//! Voice: speaking to Dhabok and hearing its answers.
//!
//! Any member of an organization may use it; what they say only becomes text
//! in their own message box, so it can do nothing their role can't. Each
//! recording heard and each answer read aloud is recorded as AI usage
//! (purpose `voice`) and charged to the organization in credits.

use sqlx::PgPool;
use uuid::Uuid;

use crate::context;
use crate::credits;
use crate::error::TenancyError;
use crate::tenants::require_member;

/// Refuses unless the caller belongs to the organization and it has credits.
///
/// # Errors
/// `NotFound` (not a member); `InsufficientCredits`; database errors.
pub async fn check(pool: &PgPool, actor: Uuid, tenant_id: Uuid) -> Result<(), TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    require_member(&mut tx, tenant_id, actor).await?;
    credits::require_credits(&mut tx, tenant_id).await?;
    tx.commit().await?;
    Ok(())
}

/// One call to a speech model.
#[derive(Clone, Copy, Debug)]
pub struct VoiceUse<'a> {
    pub model_id: Uuid,
    /// Seconds heard (listening) or characters read (speaking).
    pub units: u32,
    pub latency_ms: u32,
    /// `None` when it worked, otherwise the error code.
    pub error: Option<&'a str>,
}

/// Records a speech call and charges its cost.
///
/// # Errors
/// Database errors.
pub async fn record(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    use_: VoiceUse<'_>,
) -> Result<(), TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let usage_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO ai_usage (id, model_id, tenant_id, user_id, purpose, input_tokens, output_tokens,
                               cost_usd, latency_ms, status, error_code)
         SELECT $1, m.id, $3, $4, 'voice', $5, 0,
                round($5::numeric * m.input_price / 1000000, 8),
                $6, CASE WHEN $7::text IS NULL THEN 'ok' ELSE 'error' END, $7
           FROM ai_models m WHERE m.id = $2",
    )
    .bind(usage_id)
    .bind(use_.model_id)
    .bind(tenant_id)
    .bind(actor)
    .bind(i32::try_from(use_.units).unwrap_or(i32::MAX))
    .bind(i32::try_from(use_.latency_ms).unwrap_or(i32::MAX))
    .bind(use_.error)
    .execute(&mut *tx)
    .await?;
    if use_.error.is_none() {
        sqlx::query(
            "INSERT INTO credit_entries (id, tenant_id, kind, amount, usage_id, user_id)
             SELECT $1, $2, 'usage', -c.amount, $3, $4
               FROM (SELECT round(u.cost_usd * (s.value->>'credits_per_usd')::numeric, 4) AS amount
                       FROM ai_usage u, platform_settings s
                      WHERE u.id = $3 AND s.key = 'credits') c
              WHERE c.amount > 0",
        )
        .bind(Uuid::now_v7())
        .bind(tenant_id)
        .bind(usage_id)
        .bind(actor)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}
