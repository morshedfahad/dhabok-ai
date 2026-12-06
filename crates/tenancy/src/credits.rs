//! Credits (roadmap step 5, part A).
//!
//! An organization's AI use is paid with credits. Every change is a row in
//! `credit_entries`; a database trigger keeps `credit_accounts.balance` in
//! step, so the balance can never drift from its history. Staff set the price
//! (credits per US dollar of provider cost) and the starting credits in the
//! Admin Portal, and add or remove credits there.

use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool, Row as _};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::access::Permission;
use crate::context;
use crate::error::TenancyError;
use crate::tenants::require_member;

/// One change to the credits.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct CreditEntryView {
    pub id: Uuid,
    /// `starting`, `grant`, `adjustment` or `usage`.
    pub kind: String,
    /// Positive adds credits, negative uses them (a decimal string).
    pub amount: String,
    /// The balance right after this change (a decimal string).
    pub balance_after: String,
    /// Staff's reason for a grant or adjustment.
    pub reason: Option<String>,
    /// Usage: who used them.
    pub user_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// The balance and recent history.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct CreditSummary {
    /// Decimal string, may be slightly below zero after a last reply.
    pub balance: String,
    /// Credits used in the last 30 days (a positive decimal string).
    pub used_last_30_days: String,
    pub entries: Vec<CreditEntryView>,
    /// All entries, for paging.
    pub total: i64,
}

/// Grants the starting credits to a new organization (from the `credits`
/// setting). Call inside the transaction that creates it.
///
/// # Errors
/// Database errors.
pub async fn grant_starting(conn: &mut PgConnection, tenant_id: Uuid) -> Result<(), TenancyError> {
    sqlx::query(
        "INSERT INTO credit_entries (id, tenant_id, kind, amount)
         SELECT $1, $2, 'starting', (value->>'starting_credits')::numeric
           FROM platform_settings
          WHERE key = 'credits' AND (value->>'starting_credits')::numeric > 0",
    )
    .bind(Uuid::now_v7())
    .bind(tenant_id)
    .execute(conn)
    .await?;
    Ok(())
}

/// Refuses AI use when the organization has no credits left (unless AI use
/// is free: a price of 0).
///
/// # Errors
/// `InsufficientCredits`; database errors.
pub async fn require_credits(conn: &mut PgConnection, tenant_id: Uuid) -> Result<(), TenancyError> {
    let ok: bool = sqlx::query_scalar(
        "SELECT COALESCE((SELECT (value->>'credits_per_usd')::numeric = 0
                            FROM platform_settings WHERE key = 'credits'), false)
             OR COALESCE((SELECT balance > 0 FROM credit_accounts WHERE tenant_id = $1), false)",
    )
    .bind(tenant_id)
    .fetch_one(conn)
    .await?;
    if ok {
        Ok(())
    } else {
        Err(TenancyError::InsufficientCredits)
    }
}

/// Charges an AI call: its provider cost (USD) times the credit price. A
/// reply that has started is always charged, even past zero. Returns the
/// credits used.
///
/// # Errors
/// Database errors.
pub async fn charge_usage(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    workspace_id: Uuid,
    user_id: Option<Uuid>,
    usage_id: Uuid,
) -> Result<(), TenancyError> {
    sqlx::query(
        "INSERT INTO credit_entries (id, tenant_id, kind, amount, usage_id, workspace_id, user_id)
         SELECT $1, $2, 'usage', -c.amount, $3, $4, $5
           FROM (SELECT round(u.cost_usd * (s.value->>'credits_per_usd')::numeric, 4) AS amount
                   FROM ai_usage u, platform_settings s
                  WHERE u.id = $3 AND s.key = 'credits') c
          WHERE c.amount > 0",
    )
    .bind(Uuid::now_v7())
    .bind(tenant_id)
    .bind(usage_id)
    .bind(workspace_id)
    .bind(user_id)
    .execute(conn)
    .await?;
    Ok(())
}

/// The organization's balance and history, newest first. Needs
/// `billing.read` across the organization.
///
/// # Errors
/// `NotFound` for non-members; `Forbidden`; database errors.
pub async fn summary(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    (limit, offset): (i64, i64),
) -> Result<CreditSummary, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    if !access.can_tenant_wide(Permission::BillingRead) {
        return Err(TenancyError::Forbidden);
    }
    let (balance, used, total): (String, String, i64) = sqlx::query_as(
        "SELECT COALESCE((SELECT balance FROM credit_accounts WHERE tenant_id = $1), 0)::text,
                COALESCE((SELECT -sum(amount) FROM credit_entries
                           WHERE tenant_id = $1 AND kind = 'usage'
                             AND created_at > now() - interval '30 days'), 0)::text,
                (SELECT count(*) FROM credit_entries WHERE tenant_id = $1)",
    )
    .bind(tenant_id)
    .fetch_one(&mut *tx)
    .await?;
    let rows = sqlx::query(
        "SELECT e.id, e.kind, e.amount::text AS amount, e.balance_after::text AS balance_after,
                e.reason, u.display_name AS user_name, e.created_at
           FROM credit_entries e LEFT JOIN users u ON u.id = e.user_id
          WHERE e.tenant_id = $1
          ORDER BY e.created_at DESC, e.id DESC LIMIT $2 OFFSET $3",
    )
    .bind(tenant_id)
    .bind(limit.clamp(1, 100))
    .bind(offset.max(0))
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let entries = rows
        .iter()
        .map(|r| {
            Ok(CreditEntryView {
                id: r.try_get("id")?,
                kind: r.try_get("kind")?,
                amount: r.try_get("amount")?,
                balance_after: r.try_get("balance_after")?,
                reason: r.try_get("reason")?,
                user_name: r.try_get("user_name")?,
                created_at: r.try_get("created_at")?,
            })
        })
        .collect::<Result<_, sqlx::Error>>()?;
    Ok(CreditSummary {
        balance,
        used_last_30_days: used,
        entries,
        total,
    })
}
