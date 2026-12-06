//! Buying credits (roadmap step 5, part B), as the organization sees it.
//!
//! An owner picks a credit pack and a provider; [`start_order`] records a
//! `pending` order and the API sends them to the provider's payment page.
//! The order only becomes `paid` when the provider confirms the payment
//! (see the `admin::payments` side). Looking needs `billing.read`
//! organization-wide; buying needs `billing.manage`.

use serde::{Deserialize, Serialize};
use sqlx::postgres::PgRow;
use sqlx::{PgPool, Row as _};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::access::Permission;
use crate::context;
use crate::error::TenancyError;
use crate::tenants::require_member;

/// A pack that can be bought.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct PackChoice {
    pub id: Uuid,
    pub credits: String,
    pub price: String,
    /// `BDT` or `USD`.
    pub currency: String,
}

/// A switched-on provider.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ProviderChoice {
    /// `stripe` or `sslcommerz`.
    pub kind: String,
    /// Test payments only.
    pub sandbox: bool,
}

/// What can be bought, and whether the caller may.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct PurchaseOptions {
    pub can_buy: bool,
    pub packs: Vec<PackChoice>,
    pub providers: Vec<ProviderChoice>,
}

/// A purchase.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct OrderView {
    pub id: Uuid,
    pub provider: String,
    pub sandbox: bool,
    pub credits: String,
    pub amount: String,
    pub currency: String,
    /// `pending`, `paid`, `failed` or `cancelled`.
    pub status: String,
    /// Why it failed (a short code).
    pub failure: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub paid_at: Option<OffsetDateTime>,
}

/// A new order, with what the provider's page shows.
#[derive(Clone, Debug)]
pub struct NewOrder {
    pub order: OrderView,
    pub customer_name: String,
    pub customer_email: String,
}

const ORDER_COLUMNS: &str = "id, provider, sandbox, trim_scale(credits)::text AS credits,
    amount::text AS amount, currency, status, failure, created_at, paid_at";

fn order_view(r: &PgRow) -> Result<OrderView, sqlx::Error> {
    Ok(OrderView {
        id: r.try_get("id")?,
        provider: r.try_get("provider")?,
        sandbox: r.try_get("sandbox")?,
        credits: r.try_get("credits")?,
        amount: r.try_get("amount")?,
        currency: r.try_get("currency")?,
        status: r.try_get("status")?,
        failure: r.try_get("failure")?,
        created_at: r.try_get("created_at")?,
        paid_at: r.try_get("paid_at")?,
    })
}

/// Packs and switched-on providers.
///
/// # Errors
/// `NotFound` for non-members; `Forbidden` without `billing.read`; database
/// errors.
pub async fn options(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<PurchaseOptions, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    if !access.can_tenant_wide(Permission::BillingRead) {
        return Err(TenancyError::Forbidden);
    }
    let packs = sqlx::query(
        "SELECT id, trim_scale(credits)::text AS credits, price::text AS price, currency
           FROM credit_packs WHERE active ORDER BY sort_order, currency, price",
    )
    .fetch_all(&mut *tx)
    .await?
    .iter()
    .map(|r| {
        Ok(PackChoice {
            id: r.try_get("id")?,
            credits: r.try_get("credits")?,
            price: r.try_get("price")?,
            currency: r.try_get("currency")?,
        })
    })
    .collect::<Result<Vec<_>, sqlx::Error>>()?;
    let providers = sqlx::query_as::<_, (String, bool)>(
        "SELECT kind, sandbox FROM payment_providers WHERE enabled ORDER BY kind DESC",
    )
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .map(|(kind, sandbox)| ProviderChoice { kind, sandbox })
    .collect();
    tx.commit().await?;
    Ok(PurchaseOptions {
        can_buy: access.can_tenant_wide(Permission::BillingManage),
        packs,
        providers,
    })
}

/// Records a pending order for a pack through a provider.
///
/// # Errors
/// `NotFound`; `Forbidden` without `billing.manage`; validation errors on
/// `pack_id` / `provider`; database errors.
pub async fn start_order(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    pack_id: Uuid,
    provider: &str,
) -> Result<NewOrder, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    if !access.can_tenant_wide(Permission::BillingManage) {
        return Err(TenancyError::Forbidden);
    }
    let sandbox: Option<bool> =
        sqlx::query_scalar("SELECT sandbox FROM payment_providers WHERE kind = $1 AND enabled")
            .bind(provider)
            .fetch_optional(&mut *tx)
            .await?;
    let sandbox = sandbox.ok_or_else(|| TenancyError::field("provider", "invalid"))?;
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO payment_orders (id, tenant_id, pack_id, provider, sandbox, credits, amount,
                                     currency, created_by)
         SELECT $1, $2, p.id, $4, $5, p.credits, p.price, p.currency, $6
           FROM credit_packs p WHERE p.id = $3 AND p.active
         RETURNING {ORDER_COLUMNS}"
    )))
    .bind(Uuid::now_v7())
    .bind(tenant_id)
    .bind(pack_id)
    .bind(provider)
    .bind(sandbox)
    .bind(actor)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| TenancyError::field("pack_id", "invalid"))?;
    let (customer_name, customer_email): (String, String) =
        sqlx::query_as("SELECT display_name, email FROM users WHERE id = $1")
            .bind(actor)
            .fetch_one(&mut *tx)
            .await?;
    tx.commit().await?;
    Ok(NewOrder {
        order: order_view(&row)?,
        customer_name,
        customer_email,
    })
}

/// Notes the provider's checkout session on a pending order.
///
/// # Errors
/// Database errors.
pub async fn set_reference(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    order_id: Uuid,
    reference: &str,
) -> Result<(), TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    sqlx::query(
        "UPDATE payment_orders SET provider_ref = $3, updated_at = now()
          WHERE tenant_id = $1 AND id = $2 AND status = 'pending'",
    )
    .bind(tenant_id)
    .bind(order_id)
    .bind(reference)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Marks a pending order failed (the provider's page couldn't be opened).
///
/// # Errors
/// Database errors.
pub async fn fail_order(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    order_id: Uuid,
    reason: &str,
) -> Result<(), TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    sqlx::query("SELECT close_payment_order($1, 'failed', $2)")
        .bind(order_id)
        .bind(reason)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

/// The organization's purchases, newest first (the last 100).
///
/// # Errors
/// `NotFound`; `Forbidden` without `billing.read`; database errors.
pub async fn orders(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<Vec<OrderView>, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    if !access.can_tenant_wide(Permission::BillingRead) {
        return Err(TenancyError::Forbidden);
    }
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {ORDER_COLUMNS} FROM payment_orders
          WHERE tenant_id = $1 ORDER BY created_at DESC, id DESC LIMIT 100"
    )))
    .bind(tenant_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(rows.iter().map(order_view).collect::<Result<_, _>>()?)
}

/// One purchase, with the provider's reference (for checking it).
///
/// # Errors
/// `NotFound`; `Forbidden` without `billing.read`; database errors.
pub async fn order(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    order_id: Uuid,
) -> Result<(OrderView, Option<String>), TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    if !access.can_tenant_wide(Permission::BillingRead) {
        return Err(TenancyError::Forbidden);
    }
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {ORDER_COLUMNS}, provider_ref FROM payment_orders WHERE tenant_id = $1 AND id = $2"
    )))
    .bind(tenant_id)
    .bind(order_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(TenancyError::NotFound)?;
    tx.commit().await?;
    Ok((order_view(&row)?, row.try_get("provider_ref")?))
}
