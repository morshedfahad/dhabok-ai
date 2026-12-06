//! Payments, as platform staff manage them (roadmap step 5, part B): the
//! payment providers (sandbox or real money, credentials sealed with the
//! master key and never returned), the credit packs organizations can buy,
//! and every purchase. Changes are audited.
//!
//! Also the platform-side steps of a purchase that no signed-in person
//! drives (a provider calling back): reading an order and its provider's
//! credentials, and completing or closing it.

use infrastructure::crypto::SecretBox;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Postgres, Row as _, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::RequestMeta;
use crate::access::{AdminPermission, PlatformAccess};
use crate::audit::{self, Actor};
use crate::error::AdminError;

/// The providers, in display order.
pub const KINDS: [&str; 2] = ["sslcommerz", "stripe"];

fn invalid(field: &'static str) -> AdminError {
    AdminError::Validation {
        field,
        code: "invalid",
    }
}

fn required(field: &'static str) -> AdminError {
    AdminError::Validation {
        field,
        code: "required",
    }
}

fn secret_context(kind: &str) -> String {
    format!("payment_provider:{kind}:secret")
}

fn webhook_context(kind: &str) -> String {
    format!("payment_provider:{kind}:webhook")
}

/// A provider as staff see it. Credentials are never returned, only whether
/// they are saved.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ProviderView {
    /// `stripe` or `sslcommerz`.
    pub kind: String,
    /// Test payments only (no real money).
    pub sandbox: bool,
    pub enabled: bool,
    /// SSLCommerz: the store id.
    pub account_id: Option<String>,
    pub has_secret: bool,
    /// Stripe: a webhook signing secret is saved.
    pub has_webhook_secret: bool,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// Changes to a provider. Empty secrets keep the saved ones.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct ProviderUpdate {
    pub sandbox: bool,
    pub enabled: bool,
    /// SSLCommerz: the store id.
    #[serde(default)]
    pub account_id: Option<String>,
    /// Stripe: the secret key (`sk_test_…` for the sandbox). SSLCommerz: the
    /// store password.
    #[serde(default)]
    pub secret: Option<String>,
    /// Stripe: the webhook signing secret (`whsec_…`), optional.
    #[serde(default)]
    pub webhook_secret: Option<String>,
}

fn provider_view(r: &PgRow) -> Result<ProviderView, sqlx::Error> {
    Ok(ProviderView {
        kind: r.try_get("kind")?,
        sandbox: r.try_get("sandbox")?,
        enabled: r.try_get("enabled")?,
        account_id: r.try_get("account_id")?,
        has_secret: r.try_get("has_secret")?,
        has_webhook_secret: r.try_get("has_webhook_secret")?,
        updated_at: r.try_get("updated_at")?,
    })
}

const PROVIDER_COLUMNS: &str = "kind, sandbox, enabled, account_id,
    secret_sealed IS NOT NULL AS has_secret, webhook_secret_sealed IS NOT NULL AS has_webhook_secret,
    updated_at";

/// The providers. Needs `admin.billing.read`.
///
/// # Errors
/// `Forbidden`; database errors.
pub async fn providers(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<Vec<ProviderView>, AdminError> {
    access.require(AdminPermission::BillingRead)?;
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {PROVIDER_COLUMNS} FROM payment_providers ORDER BY kind DESC"
    )))
    .fetch_all(conn)
    .await?;
    Ok(rows.iter().map(provider_view).collect::<Result<_, _>>()?)
}

fn trimmed(v: Option<&String>) -> Option<&str> {
    v.map(|s| s.trim()).filter(|s| !s.is_empty())
}

/// Changes a provider. Needs `admin.billing.manage`.
///
/// Rules: a Stripe key must match the mode (`sk_test_` for the sandbox);
/// switching between sandbox and real money needs the credentials again, so
/// sandbox credentials are never used for real money or the other way round;
/// a provider can only be switched on with its credentials saved.
///
/// # Errors
/// `Forbidden`; `NotFound`; `Validation` (`account_id`, `secret`,
/// `webhook_secret`); database errors.
pub async fn update_provider(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    secrets: &SecretBox,
    kind: &str,
    change: &ProviderUpdate,
    meta: &RequestMeta,
) -> Result<ProviderView, AdminError> {
    access.require(AdminPermission::BillingManage)?;
    let before: Option<(bool, bool, Option<String>, bool)> = sqlx::query_as(
        "SELECT sandbox, enabled, account_id, secret_sealed IS NOT NULL
           FROM payment_providers WHERE kind = $1 FOR UPDATE",
    )
    .bind(kind)
    .fetch_optional(&mut **tx)
    .await?;
    let (old_sandbox, old_enabled, old_account, had_secret) = before.ok_or(AdminError::NotFound)?;
    let secret = trimmed(change.secret.as_ref());
    let webhook = trimmed(change.webhook_secret.as_ref());
    let account = match kind {
        "sslcommerz" => {
            let id = trimmed(change.account_id.as_ref()).ok_or_else(|| required("account_id"))?;
            if !payments::sslcommerz::valid_store_id(id) {
                return Err(invalid("account_id"));
            }
            Some(id.to_owned())
        }
        _ => None,
    };
    if let Some(s) = secret {
        let ok = match kind {
            "stripe" => payments::stripe::key_mode(s) == Some(change.sandbox),
            _ => s.len() <= 200 && !s.chars().any(char::is_control),
        };
        if !ok {
            return Err(invalid("secret"));
        }
    }
    if let Some(w) = webhook
        && (kind != "stripe"
            || !w.starts_with("whsec_")
            || w.len() > 200
            || !w.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
    {
        return Err(invalid("webhook_secret"));
    }
    // Credentials belong to one mode and one account.
    let switched =
        change.sandbox != old_sandbox || (old_account.is_some() && account != old_account);
    if switched && secret.is_none() && had_secret {
        return Err(required("secret"));
    }
    if change.enabled && secret.is_none() && !had_secret {
        return Err(required("secret"));
    }
    let seal = |value: Option<&str>, context: String| -> Result<Option<Vec<u8>>, AdminError> {
        value
            .map(|v| {
                secrets
                    .seal(v.as_bytes(), &context)
                    .map_err(|_| invalid("secret"))
            })
            .transpose()
    };
    let sealed_secret = seal(secret, secret_context(kind))?;
    let sealed_webhook = seal(webhook, webhook_context(kind))?;
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE payment_providers
            SET sandbox = $2, enabled = $3, account_id = $4,
                secret_sealed = COALESCE($5, secret_sealed),
                -- A webhook secret belongs to one mode too.
                webhook_secret_sealed = CASE WHEN $6::bytea IS NOT NULL THEN $6
                                             WHEN $7 THEN NULL
                                             ELSE webhook_secret_sealed END,
                updated_at = now(), updated_by = $8
          WHERE kind = $1
          RETURNING {PROVIDER_COLUMNS}"
    )))
    .bind(kind)
    .bind(change.sandbox)
    .bind(change.enabled)
    .bind(&account)
    .bind(sealed_secret)
    .bind(sealed_webhook)
    .bind(switched)
    .bind(access.user_id)
    .fetch_one(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "payment_provider.updated",
        ("payment_provider", kind),
        json!({
            "sandbox": { "from": old_sandbox, "to": change.sandbox },
            "enabled": { "from": old_enabled, "to": change.enabled },
            "account_id": account,
            "secret_changed": secret.is_some(),
            "webhook_secret_changed": webhook.is_some(),
        }),
        meta,
    )
    .await?;
    Ok(provider_view(&row)?)
}

/// A credit pack.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct PackView {
    pub id: Uuid,
    /// Decimal string.
    pub credits: String,
    /// Decimal string with two decimals.
    pub price: String,
    /// `BDT` or `USD`.
    pub currency: String,
    pub active: bool,
    pub sort_order: i32,
}

/// A new or changed pack.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct PackInput {
    /// Whole credits, 1 to 100,000,000.
    pub credits: String,
    /// Up to two decimals, e.g. `"499"` or `"4.99"`.
    pub price: String,
    pub currency: String,
    #[serde(default = "yes")]
    pub active: bool,
    #[serde(default)]
    pub sort_order: i32,
}

const fn yes() -> bool {
    true
}

fn pack_view(r: &PgRow) -> Result<PackView, sqlx::Error> {
    Ok(PackView {
        id: r.try_get("id")?,
        credits: r.try_get("credits")?,
        price: r.try_get("price")?,
        currency: r.try_get("currency")?,
        active: r.try_get("active")?,
        sort_order: r.try_get("sort_order")?,
    })
}

const PACK_COLUMNS: &str =
    "id, trim_scale(credits)::text AS credits, price::text AS price, currency, active, sort_order";

struct CheckedPack {
    credits: i64,
    price: String,
}

fn check_pack(input: &PackInput) -> Result<CheckedPack, AdminError> {
    let credits = input
        .credits
        .trim()
        .parse::<i64>()
        .ok()
        .filter(|c| (1..=100_000_000).contains(c))
        .ok_or_else(|| invalid("credits"))?;
    let minor = payments::money::to_minor(&input.price).ok_or_else(|| invalid("price"))?;
    if !matches!(input.currency.as_str(), "BDT" | "USD") {
        return Err(invalid("currency"));
    }
    Ok(CheckedPack {
        credits,
        price: payments::money::from_minor(minor),
    })
}

/// Every pack, in display order. Needs `admin.billing.read`.
///
/// # Errors
/// `Forbidden`; database errors.
pub async fn packs(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<Vec<PackView>, AdminError> {
    access.require(AdminPermission::BillingRead)?;
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {PACK_COLUMNS} FROM credit_packs ORDER BY sort_order, currency, price"
    )))
    .fetch_all(conn)
    .await?;
    Ok(rows.iter().map(pack_view).collect::<Result<_, _>>()?)
}

/// Adds a pack. Needs `admin.billing.manage`.
///
/// # Errors
/// `Forbidden`; `Validation` (`credits`, `price`, `currency`); database errors.
pub async fn create_pack(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    input: &PackInput,
    meta: &RequestMeta,
) -> Result<PackView, AdminError> {
    access.require(AdminPermission::BillingManage)?;
    let checked = check_pack(input)?;
    let id = Uuid::now_v7();
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "INSERT INTO credit_packs (id, credits, price, currency, active, sort_order, updated_by)
         VALUES ($1, $2, $3::numeric, $4, $5, $6, $7)
         RETURNING {PACK_COLUMNS}"
    )))
    .bind(id)
    .bind(checked.credits)
    .bind(&checked.price)
    .bind(&input.currency)
    .bind(input.active)
    .bind(input.sort_order)
    .bind(access.user_id)
    .fetch_one(&mut **tx)
    .await?;
    let view = pack_view(&row)?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "credit_pack.created",
        ("credit_pack", &id.to_string()),
        json!({ "credits": view.credits, "price": view.price, "currency": view.currency, "active": view.active }),
        meta,
    )
    .await?;
    Ok(view)
}

/// Changes a pack. Orders already made keep their own credits and price.
/// Needs `admin.billing.manage`.
///
/// # Errors
/// As [`create_pack`], plus `NotFound`.
pub async fn update_pack(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    id: Uuid,
    input: &PackInput,
    meta: &RequestMeta,
) -> Result<PackView, AdminError> {
    access.require(AdminPermission::BillingManage)?;
    let checked = check_pack(input)?;
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "UPDATE credit_packs SET credits = $2, price = $3::numeric, currency = $4, active = $5,
                sort_order = $6, updated_at = now(), updated_by = $7
          WHERE id = $1
          RETURNING {PACK_COLUMNS}"
    )))
    .bind(id)
    .bind(checked.credits)
    .bind(&checked.price)
    .bind(&input.currency)
    .bind(input.active)
    .bind(input.sort_order)
    .bind(access.user_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(AdminError::NotFound)?;
    let view = pack_view(&row)?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "credit_pack.updated",
        ("credit_pack", &id.to_string()),
        json!({ "credits": view.credits, "price": view.price, "currency": view.currency, "active": view.active }),
        meta,
    )
    .await?;
    Ok(view)
}

/// A purchase, as staff see it.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct OrderView {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub tenant_name: String,
    pub provider: String,
    pub sandbox: bool,
    pub credits: String,
    pub amount: String,
    pub currency: String,
    /// `pending`, `paid`, `failed` or `cancelled`.
    pub status: String,
    pub failure: Option<String>,
    pub by_email: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub paid_at: Option<OffsetDateTime>,
}

/// A page of purchases.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct OrderPage {
    pub items: Vec<OrderView>,
    pub total: i64,
}

/// Purchases, newest first. Needs `admin.billing.read`.
///
/// # Errors
/// `Forbidden`; database errors.
pub async fn orders(
    conn: &mut PgConnection,
    access: &PlatformAccess,
    (limit, offset): (i64, i64),
) -> Result<OrderPage, AdminError> {
    access.require(AdminPermission::BillingRead)?;
    let total: i64 = sqlx::query_scalar("SELECT count(*) FROM payment_orders")
        .fetch_one(&mut *conn)
        .await?;
    let rows = sqlx::query(
        "SELECT o.id, o.tenant_id, t.name AS tenant_name, o.provider, o.sandbox,
                trim_scale(o.credits)::text AS credits, o.amount::text AS amount, o.currency,
                o.status, o.failure, u.email AS by_email, o.created_at, o.paid_at
           FROM payment_orders o
           JOIN tenants t ON t.id = o.tenant_id
           LEFT JOIN users u ON u.id = o.created_by
          ORDER BY o.created_at DESC, o.id DESC LIMIT $1 OFFSET $2",
    )
    .bind(limit)
    .bind(offset)
    .fetch_all(&mut *conn)
    .await?;
    let items = rows
        .iter()
        .map(|r| {
            Ok(OrderView {
                id: r.try_get("id")?,
                tenant_id: r.try_get("tenant_id")?,
                tenant_name: r.try_get("tenant_name")?,
                provider: r.try_get("provider")?,
                sandbox: r.try_get("sandbox")?,
                credits: r.try_get("credits")?,
                amount: r.try_get("amount")?,
                currency: r.try_get("currency")?,
                status: r.try_get("status")?,
                failure: r.try_get("failure")?,
                by_email: r.try_get("by_email")?,
                created_at: r.try_get("created_at")?,
                paid_at: r.try_get("paid_at")?,
            })
        })
        .collect::<Result<_, sqlx::Error>>()?;
    Ok(OrderPage { items, total })
}

// ---------- the platform side of a purchase (no staff permission) ----------

/// A provider ready to call: its mode and opened credentials.
#[derive(Clone, Debug)]
pub enum Runtime {
    Stripe {
        sandbox: bool,
        secret_key: String,
        webhook_secret: Option<String>,
    },
    SslCommerz {
        sandbox: bool,
        store_id: String,
        store_password: String,
    },
}

impl Runtime {
    #[must_use]
    pub const fn sandbox(&self) -> bool {
        match self {
            Self::Stripe { sandbox, .. } | Self::SslCommerz { sandbox, .. } => *sandbox,
        }
    }
}

/// sandbox, enabled, account id, sealed secret, sealed webhook secret.
type ProviderRow = (bool, bool, Option<String>, Option<Vec<u8>>, Option<Vec<u8>>);

/// A provider's credentials, opened. `None` when it has none saved, or when
/// `only_enabled` and it is switched off (new purchases need it switched on;
/// checking a purchase already made doesn't).
///
/// # Errors
/// Database errors; a sealed value that won't open is reported as `None`
/// (and logged).
pub async fn runtime(
    conn: &mut PgConnection,
    secrets: &SecretBox,
    kind: &str,
    only_enabled: bool,
) -> Result<Option<Runtime>, AdminError> {
    let row: Option<ProviderRow> = sqlx::query_as(
        "SELECT sandbox, enabled, account_id, secret_sealed, webhook_secret_sealed
               FROM payment_providers WHERE kind = $1",
    )
    .bind(kind)
    .fetch_optional(conn)
    .await?;
    let Some((sandbox, enabled, account, Some(sealed), webhook)) = row else {
        return Ok(None);
    };
    if only_enabled && !enabled {
        return Ok(None);
    }
    let open = |sealed: &[u8], context: String| {
        secrets
            .open(sealed, &context)
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
    };
    let Some(secret) = open(&sealed, secret_context(kind)) else {
        tracing::error!(kind, "a payment provider's secret could not be opened");
        return Ok(None);
    };
    Ok(match kind {
        "stripe" => Some(Runtime::Stripe {
            sandbox,
            secret_key: secret,
            webhook_secret: webhook.and_then(|w| open(&w, webhook_context(kind))),
        }),
        "sslcommerz" => account.map(|store_id| Runtime::SslCommerz {
            sandbox,
            store_id,
            store_password: secret,
        }),
        _ => None,
    })
}

/// An order, as a provider's callback needs it.
#[derive(Clone, Debug)]
pub struct CallbackOrder {
    pub tenant_id: Uuid,
    pub provider: String,
    pub sandbox: bool,
    pub status: String,
    pub provider_ref: Option<String>,
}

/// Reads an order for a provider's callback.
///
/// # Errors
/// Database errors.
pub async fn callback_order(
    conn: &mut PgConnection,
    order_id: Uuid,
) -> Result<Option<CallbackOrder>, AdminError> {
    let row: Option<(Uuid, String, bool, String, Option<String>)> = sqlx::query_as(
        "SELECT tenant_id, provider, sandbox, status, provider_ref FROM payment_orders WHERE id = $1",
    )
    .bind(order_id)
    .fetch_optional(conn)
    .await?;
    Ok(row.map(
        |(tenant_id, provider, sandbox, status, provider_ref)| CallbackOrder {
            tenant_id,
            provider,
            sandbox,
            status,
            provider_ref,
        },
    ))
}

/// Marks an order paid and adds its credits, if the provider confirmed
/// exactly its amount and currency. Returns `paid`, `already_paid`,
/// `mismatch` or `not_found`.
///
/// # Errors
/// Database errors.
pub async fn complete_order(
    conn: &mut PgConnection,
    order_id: Uuid,
    reference: &str,
    minor: i64,
    currency: &str,
) -> Result<String, AdminError> {
    Ok(
        sqlx::query_scalar("SELECT complete_payment_order($1, $2, $3, $4)")
            .bind(order_id)
            .bind(reference)
            .bind(minor)
            .bind(currency)
            .fetch_one(conn)
            .await?,
    )
}

/// Closes an unpaid order as `failed` or `cancelled`.
///
/// # Errors
/// Database errors.
pub async fn close_order(
    conn: &mut PgConnection,
    order_id: Uuid,
    status: &str,
    failure: &str,
) -> Result<bool, AdminError> {
    Ok(sqlx::query_scalar("SELECT close_payment_order($1, $2, $3)")
        .bind(order_id)
        .bind(status)
        .bind(failure)
        .fetch_one(conn)
        .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(credits: &str, price: &str, currency: &str) -> PackInput {
        PackInput {
            credits: credits.into(),
            price: price.into(),
            currency: currency.into(),
            active: true,
            sort_order: 0,
        }
    }

    #[test]
    fn packs_are_checked() {
        let ok = check_pack(&pack("1000", "499", "BDT")).ok();
        assert_eq!(
            ok.map(|c| (c.credits, c.price)),
            Some((1000, "499.00".into()))
        );
        let field = |p: PackInput| match check_pack(&p) {
            Err(AdminError::Validation { field, .. }) => field,
            _ => "",
        };
        assert_eq!(field(pack("0", "1", "BDT")), "credits");
        assert_eq!(field(pack("1.5", "1", "BDT")), "credits");
        assert_eq!(field(pack("10", "0", "BDT")), "price");
        assert_eq!(field(pack("10", "1.999", "USD")), "price");
        assert_eq!(field(pack("10", "1", "EUR")), "currency");
    }
}
