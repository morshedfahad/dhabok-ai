//! Dropshipping (module `shop`): an organization's supplier accounts (CJ
//! Dropshipping) and the shop products a supplier sends to buyers.
//!
//! The API talks to the supplier and seals its keys; this module keeps the
//! settings, the sealed bytes and what each product costs. Supplier prices
//! are US cents and the exchange rate is poisha per dollar, so prices stay
//! exact.
//!
//! Rights: `shop.read` sees suppliers and costs; `shop.manage` connects a
//! supplier, searches it and adds its products.

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::audit::{self, Event};
use crate::context::{self, RequestMeta};
use crate::error::TenancyError;
use crate::modules::keys;
use crate::shop::{self, ProductView, from_minor, to_minor};

/// Suppliers that can be connected.
pub const PROVIDERS: &[&str] = &["cj"];

/// The sealing context of a supplier's API key or token.
#[must_use]
pub fn secret_context(tenant_id: Uuid, provider: &str, what: &str) -> String {
    format!("shop_supplier:{tenant_id}:{provider}:{what}")
}

// ---------- money ----------

/// `325` cents → `"3.25"`.
#[must_use]
pub fn dollars(cents: i64) -> String {
    format!("{}.{:02}", cents / 100, cents % 100)
}

/// The shop price for a supplier's cost and shipping (US cents), at a rate
/// (poisha per dollar) plus a markup: rounded up to whole ten taka.
#[must_use]
pub fn price_minor(cost_cents: i64, shipping_cents: i64, rate_poisha: i64, markup: i64) -> i64 {
    let total = u128::try_from((cost_cents + shipping_cents).max(0)).unwrap_or(0);
    let rate = u128::try_from(rate_poisha.max(0)).unwrap_or(0);
    let up = u128::try_from((100 + markup).max(0)).unwrap_or(0);
    // cents × poisha/dollar × (100 + markup)% → poisha.
    let poisha = (total * rate * up).div_ceil(10_000);
    let rounded = poisha.div_ceil(1_000) * 1_000;
    i64::try_from(rounded)
        .unwrap_or(i64::MAX)
        .clamp(1_000, 999_999_999)
}

// ---------- suppliers ----------

/// A connected supplier, as the organization sees it (keys never shown).
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct SupplierView {
    /// `cj`.
    pub provider: String,
    /// Taka per US dollar, e.g. `"122.50"`.
    pub usd_rate: String,
    pub markup_percent: i32,
    /// Where buyers are, e.g. `BD`.
    pub ship_to: String,
    pub keep_prices: bool,
    pub enabled: bool,
    /// Why the last call to the supplier failed, or `None`.
    pub last_error: Option<String>,
    /// Shop products this supplier sends.
    pub products: i64,
}

type SupplierRow = (String, i32, i32, String, bool, bool, Option<String>, i64);

pub(crate) async fn suppliers_in(
    tx: &mut Transaction<'static, Postgres>,
) -> Result<Vec<SupplierView>, TenancyError> {
    let rows: Vec<SupplierRow> = sqlx::query_as(
        "SELECT p.provider, p.usd_rate_poisha, p.markup_percent, p.ship_to, p.keep_prices,
                p.enabled, p.last_error,
                (SELECT count(*) FROM shop_supplies s WHERE s.provider = p.provider)
           FROM shop_suppliers p ORDER BY p.provider",
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| SupplierView {
            provider: r.0,
            usd_rate: from_minor(i64::from(r.1)),
            markup_percent: r.2,
            ship_to: r.3,
            keep_prices: r.4,
            enabled: r.5,
            last_error: r.6,
            products: r.7,
        })
        .collect())
}

/// A supplier's settings to save. The API checks the key with the
/// supplier and seals it.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct SupplierInput {
    /// The supplier's API key. Leave empty to keep the saved one.
    #[serde(default)]
    pub api_key: Option<String>,
    /// Taka per US dollar, e.g. `"122.50"`.
    pub usd_rate: String,
    #[serde(default = "default_markup")]
    pub markup_percent: i32,
    #[serde(default = "default_ship_to")]
    pub ship_to: String,
    #[serde(default = "yes")]
    pub keep_prices: bool,
    #[serde(default = "yes")]
    pub enabled: bool,
}

const fn default_markup() -> i32 {
    40
}
fn default_ship_to() -> String {
    "BD".to_owned()
}
const fn yes() -> bool {
    true
}

/// A sealed key and token to save with the settings.
#[derive(Clone, Debug, Default)]
pub struct SealedKeys {
    pub api_key: Option<Vec<u8>>,
    pub token: Option<(Vec<u8>, OffsetDateTime)>,
}

/// Saves a supplier's settings (and a new sealed key and token). Needs
/// `shop.manage`.
///
/// # Errors
/// `Validation` (`provider`, `usd_rate`, `markup_percent`, `ship_to`,
/// `api_key: required` the first time); `Forbidden`.
pub async fn save_supplier(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    provider: &str,
    input: &SupplierInput,
    keys: SealedKeys,
    meta: &RequestMeta,
) -> Result<SupplierView, TenancyError> {
    if !PROVIDERS.contains(&provider) {
        return Err(TenancyError::field("provider", "invalid"));
    }
    let rate = to_minor(&input.usd_rate, false)
        .filter(|r| (100..=10_000_000).contains(r))
        .ok_or_else(|| TenancyError::field("usd_rate", "invalid"))?;
    if !(0..=1000).contains(&input.markup_percent) {
        return Err(TenancyError::field("markup_percent", "invalid"));
    }
    let ship_to = input.ship_to.trim().to_ascii_uppercase();
    if ship_to.len() != 2 || !ship_to.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(TenancyError::field("ship_to", "invalid"));
    }
    let mut tx = shop::manage_tx(pool, actor, tenant_id).await?;
    let exists: Option<bool> =
        sqlx::query_scalar("SELECT true FROM shop_suppliers WHERE provider = $1")
            .bind(provider)
            .fetch_optional(&mut *tx)
            .await?;
    if exists.is_none() && keys.api_key.is_none() {
        return Err(TenancyError::field("api_key", "required"));
    }
    let key_changed = keys.api_key.is_some();
    let (token, expires) = keys.token.map_or((None, None), |(t, e)| (Some(t), Some(e)));
    sqlx::query(
        "INSERT INTO shop_suppliers (tenant_id, provider, api_key_sealed, token_sealed, token_expires_at,
                                     usd_rate_poisha, markup_percent, ship_to, keep_prices, enabled)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
         ON CONFLICT (tenant_id, provider) DO UPDATE SET
            api_key_sealed = CASE WHEN $11 THEN EXCLUDED.api_key_sealed ELSE shop_suppliers.api_key_sealed END,
            token_sealed = CASE WHEN $11 THEN EXCLUDED.token_sealed ELSE shop_suppliers.token_sealed END,
            token_expires_at = CASE WHEN $11 THEN EXCLUDED.token_expires_at ELSE shop_suppliers.token_expires_at END,
            usd_rate_poisha = EXCLUDED.usd_rate_poisha, markup_percent = EXCLUDED.markup_percent,
            ship_to = EXCLUDED.ship_to, keep_prices = EXCLUDED.keep_prices, enabled = EXCLUDED.enabled,
            last_error = CASE WHEN $11 THEN NULL ELSE shop_suppliers.last_error END,
            updated_at = now()",
    )
    .bind(tenant_id)
    .bind(provider)
    .bind(keys.api_key.unwrap_or_default())
    .bind(token)
    .bind(expires)
    .bind(i32::try_from(rate).unwrap_or(i32::MAX))
    .bind(input.markup_percent)
    .bind(&ship_to)
    .bind(input.keep_prices)
    .bind(input.enabled)
    .bind(key_changed)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: None,
            actor_user_id: Some(actor),
            action: "shop.supplier.saved",
            target_type: "shop_supplier",
            target_id: Some(provider.to_owned()),
            metadata: json!({
                "usd_rate": from_minor(rate), "markup_percent": input.markup_percent,
                "ship_to": ship_to, "keep_prices": input.keep_prices, "enabled": input.enabled,
                "key_changed": key_changed,
            }),
        },
        meta,
    )
    .await?;
    let view = suppliers_in(&mut tx)
        .await?
        .into_iter()
        .find(|s| s.provider == provider)
        .ok_or(TenancyError::NotFound)?;
    tx.commit().await?;
    Ok(view)
}

/// What calling a supplier needs: its sealed key and token, and how prices
/// are made.
#[derive(Clone, Debug)]
pub struct SupplierAccess {
    pub tenant_id: Uuid,
    pub provider: String,
    pub api_key_sealed: Vec<u8>,
    pub token_sealed: Option<Vec<u8>>,
    pub token_expires_at: Option<OffsetDateTime>,
    pub usd_rate_poisha: i64,
    pub markup_percent: i64,
    pub ship_to: String,
    pub keep_prices: bool,
    pub enabled: bool,
}

impl SupplierAccess {
    /// The shop price for a cost and shipping (US cents).
    #[must_use]
    pub fn price(&self, cost_cents: i64, shipping_cents: i64) -> i64 {
        price_minor(
            cost_cents,
            shipping_cents,
            self.usd_rate_poisha,
            self.markup_percent,
        )
    }
}

type AccessRow = (
    Vec<u8>,
    Option<Vec<u8>>,
    Option<OffsetDateTime>,
    i32,
    i32,
    String,
    bool,
    bool,
);

async fn access_in(
    tx: &mut Transaction<'static, Postgres>,
    tenant_id: Uuid,
    provider: &str,
) -> Result<SupplierAccess, TenancyError> {
    let r: AccessRow = sqlx::query_as(
        "SELECT api_key_sealed, token_sealed, token_expires_at, usd_rate_poisha, markup_percent,
                ship_to, keep_prices, enabled
           FROM shop_suppliers WHERE provider = $1",
    )
    .bind(provider)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(TenancyError::NotFound)?;
    Ok(SupplierAccess {
        tenant_id,
        provider: provider.to_owned(),
        api_key_sealed: r.0,
        token_sealed: r.1,
        token_expires_at: r.2,
        usd_rate_poisha: i64::from(r.3),
        markup_percent: i64::from(r.4),
        ship_to: r.5,
        keep_prices: r.6,
        enabled: r.7,
    })
}

/// A connected supplier, to search it or add its products. Needs
/// `shop.manage`.
///
/// # Errors
/// `NotFound` (not connected), `Forbidden`, `ModuleNotEnabled`.
pub async fn supplier(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    provider: &str,
) -> Result<SupplierAccess, TenancyError> {
    let mut tx = shop::manage_tx(pool, actor, tenant_id).await?;
    let access = access_in(&mut tx, tenant_id, provider).await?;
    tx.commit().await?;
    Ok(access)
}

/// The organization's transaction for the worker (no person), when the
/// shop module is on.
async fn worker_tx(
    pool: &PgPool,
    tenant_id: Uuid,
) -> Result<Transaction<'static, Postgres>, TenancyError> {
    let mut tx = context::scoped(pool, Uuid::nil(), Some(tenant_id)).await?;
    let enabled = crate::modules::enabled(&mut tx, tenant_id).await?;
    if !enabled.iter().any(|k| k == keys::SHOP) {
        return Err(TenancyError::NotFound);
    }
    Ok(tx)
}

/// Saves a new sealed access token got with the saved key.
///
/// # Errors
/// Database errors.
pub async fn save_token(
    pool: &PgPool,
    tenant_id: Uuid,
    provider: &str,
    sealed: &[u8],
    expires_at: OffsetDateTime,
) -> Result<(), TenancyError> {
    let mut tx = context::scoped(pool, Uuid::nil(), Some(tenant_id)).await?;
    sqlx::query(
        "UPDATE shop_suppliers SET token_sealed = $2, token_expires_at = $3, last_error = NULL,
                updated_at = now()
          WHERE provider = $1",
    )
    .bind(provider)
    .bind(sealed)
    .bind(expires_at)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Records why a call to the supplier failed (a short code), or clears it.
///
/// # Errors
/// Database errors.
pub async fn supplier_error(
    pool: &PgPool,
    tenant_id: Uuid,
    provider: &str,
    code: Option<&str>,
) -> Result<(), TenancyError> {
    let mut tx = context::scoped(pool, Uuid::nil(), Some(tenant_id)).await?;
    sqlx::query(
        "UPDATE shop_suppliers SET last_error = $2, updated_at = now() WHERE provider = $1",
    )
    .bind(provider)
    .bind(code.map(|c| c.chars().take(100).collect::<String>()))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

// ---------- supplied products ----------

/// What the supplier says about a shop product.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct SupplyView {
    /// `cj`.
    pub provider: String,
    pub supplier_product_id: String,
    pub variant_name: String,
    /// US dollars, e.g. `"3.25"`.
    pub cost: String,
    /// US dollars to ship one to the buyer's country.
    pub shipping: String,
    pub logistic_name: String,
    /// Days to arrive, e.g. `"7-12"`.
    pub shipping_days: String,
    /// `None`: not known.
    pub supplier_stock: Option<i32>,
    #[serde(with = "time::serde::rfc3339")]
    pub checked_at: OffsetDateTime,
    /// `gone` (no longer sold), `out_of_stock`, or another failure code.
    pub last_error: Option<String>,
}

/// The columns [`supply_view`] reads, after a product's own.
pub(crate) const SUPPLY_COLUMNS: &str = "s.provider, s.supplier_product_id, s.variant_name,
        s.cost_cents, s.shipping_cents, s.logistic_name, s.shipping_days, s.supplier_stock,
        s.checked_at, s.last_error";

/// Reads [`SUPPLY_COLUMNS`] from `at` on.
pub(crate) fn supply_view(
    r: &sqlx::postgres::PgRow,
    at: usize,
) -> Result<Option<SupplyView>, sqlx::Error> {
    use sqlx::Row as _;
    let Some(provider) = r.try_get::<Option<String>, _>(at)? else {
        return Ok(None);
    };
    Ok(Some(SupplyView {
        provider,
        supplier_product_id: r.try_get(at + 1)?,
        variant_name: r.try_get(at + 2)?,
        cost: dollars(i64::from(r.try_get::<i32, _>(at + 3)?)),
        shipping: dollars(i64::from(r.try_get::<i32, _>(at + 4)?)),
        logistic_name: r.try_get(at + 5)?,
        shipping_days: r.try_get(at + 6)?,
        supplier_stock: r.try_get(at + 7)?,
        checked_at: r.try_get(at + 8)?,
        last_error: r.try_get(at + 9)?,
    }))
}

/// A supplier's product to add to the shop (read from the supplier by the
/// API).
#[derive(Clone, Debug)]
pub struct Imported {
    pub supplier_product_id: String,
    pub supplier_variant_id: String,
    pub name: String,
    pub description: String,
    pub variant_name: String,
    pub cost_cents: i64,
    pub shipping_cents: i64,
    pub ship_from: String,
    pub logistic_name: String,
    pub shipping_days: String,
    pub supplier_stock: Option<i32>,
}

fn cents(v: i64) -> i32 {
    i32::try_from(v.clamp(0, 100_000_000)).unwrap_or(0)
}

fn clip(s: &str, n: usize) -> String {
    s.trim().chars().take(n).collect()
}

/// Adds a supplier's product to the shop at `price_minor` (shown, unless
/// the supplier has none left). Needs `shop.manage`.
///
/// # Errors
/// `Conflict("already_added")` when that variant is in the shop already;
/// `Validation` (`name`); `Forbidden`.
pub async fn import(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    provider: &str,
    item: &Imported,
    price_minor: i64,
    meta: &RequestMeta,
) -> Result<ProductView, TenancyError> {
    let name = clip(&item.name, 200);
    if name.is_empty() {
        return Err(TenancyError::field("name", "invalid"));
    }
    let mut tx = shop::manage_tx(pool, actor, tenant_id).await?;
    let taken: Option<bool> = sqlx::query_scalar(
        "SELECT true FROM shop_supplies WHERE provider = $1 AND supplier_variant_id = $2",
    )
    .bind(provider)
    .bind(&item.supplier_variant_id)
    .fetch_optional(&mut *tx)
    .await?;
    if taken.is_some() {
        return Err(TenancyError::Conflict("already_added"));
    }
    let id = Uuid::now_v7();
    let in_stock = item.supplier_stock.is_none_or(|s| s > 0);
    sqlx::query(
        "INSERT INTO shop_products (id, tenant_id, name, description, price_minor, stock, active)
         VALUES ($1, $2, $3, $4, $5, NULL, $6)",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(&name)
    .bind(clip(&item.description, 5000))
    .bind(price_minor.clamp(1, 999_999_999))
    .bind(in_stock)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO shop_supplies (product_id, tenant_id, provider, supplier_product_id,
                supplier_variant_id, variant_name, cost_cents, shipping_cents, ship_from,
                logistic_name, shipping_days, supplier_stock, last_error)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(provider)
    .bind(clip(&item.supplier_product_id, 100))
    .bind(clip(&item.supplier_variant_id, 100))
    .bind(clip(&item.variant_name, 200))
    .bind(cents(item.cost_cents))
    .bind(cents(item.shipping_cents))
    .bind(&item.ship_from)
    .bind(clip(&item.logistic_name, 100))
    .bind(clip(&item.shipping_days, 40))
    .bind(item.supplier_stock.map(|s| s.max(0)))
    .bind((!in_stock).then_some("out_of_stock"))
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: None,
            actor_user_id: Some(actor),
            action: "shop.product.imported",
            target_type: "shop_product",
            target_id: Some(id.to_string()),
            metadata: json!({
                "provider": provider, "supplier_product_id": item.supplier_product_id,
                "supplier_variant_id": item.supplier_variant_id, "price": from_minor(price_minor),
                "cost": dollars(item.cost_cents), "shipping": dollars(item.shipping_cents),
            }),
        },
        meta,
    )
    .await?;
    let view = shop::product_in(&mut tx, id).await?;
    tx.commit().await?;
    Ok(view)
}

/// A product due its daily check.
#[derive(Clone, Debug)]
pub struct DueCheck {
    pub product_id: Uuid,
    pub tenant_id: Uuid,
    pub provider: String,
}

/// Products due their daily check, across organizations (the worker).
///
/// # Errors
/// Database errors.
pub async fn claim_checks(pool: &PgPool, limit: i32) -> Result<Vec<DueCheck>, TenancyError> {
    let rows: Vec<(Uuid, Uuid, String)> = sqlx::query_as("SELECT * FROM claim_supply_checks($1)")
        .bind(limit)
        .fetch_all(pool)
        .await?;
    Ok(rows
        .into_iter()
        .map(|r| DueCheck {
            product_id: r.0,
            tenant_id: r.1,
            provider: r.2,
        })
        .collect())
}

/// A product to check, with its supplier.
#[derive(Clone, Debug)]
pub struct CheckTarget {
    pub supplier: SupplierAccess,
    pub supplier_product_id: String,
    pub supplier_variant_id: String,
    pub shipping_cents: i64,
}

/// The supplier and ids of a product to check (the worker).
///
/// # Errors
/// `NotFound` (gone, module off), database errors.
pub async fn check_target(pool: &PgPool, due: &DueCheck) -> Result<CheckTarget, TenancyError> {
    let mut tx = worker_tx(pool, due.tenant_id).await?;
    let supplier = access_in(&mut tx, due.tenant_id, &due.provider).await?;
    let row: (String, String, i32) = sqlx::query_as(
        "SELECT supplier_product_id, supplier_variant_id, shipping_cents
           FROM shop_supplies WHERE product_id = $1",
    )
    .bind(due.product_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(TenancyError::NotFound)?;
    tx.commit().await?;
    Ok(CheckTarget {
        supplier,
        supplier_product_id: row.0,
        supplier_variant_id: row.1,
        shipping_cents: i64::from(row.2),
    })
}

/// What the supplier said about a product.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Checked {
    /// Still sold: its cost now and how many are left (if known).
    Found { cost_cents: i64, stock: Option<i32> },
    /// No longer sold.
    Gone,
}

/// Keeps a product in step with what the supplier said: cost and stock;
/// the price when the organization wants that; hidden when gone or out of
/// stock, shown again when back (unless someone hid it).
///
/// # Errors
/// Database errors.
pub async fn apply_check(
    pool: &PgPool,
    target: &CheckTarget,
    product_id: Uuid,
    checked: &Checked,
) -> Result<(), TenancyError> {
    let mut tx = worker_tx(pool, target.supplier.tenant_id).await?;
    match checked {
        Checked::Gone => {
            sqlx::query("UPDATE shop_supplies SET last_error = 'gone' WHERE product_id = $1")
                .bind(product_id)
                .execute(&mut *tx)
                .await?;
            sqlx::query(
                "UPDATE shop_products SET active = false, updated_at = now() WHERE id = $1 AND active",
            )
            .bind(product_id)
            .execute(&mut *tx)
            .await?;
        }
        Checked::Found { cost_cents, stock } => {
            let out = stock.is_some_and(|s| s <= 0);
            let was: Option<String> = sqlx::query_scalar(
                "UPDATE shop_supplies s SET cost_cents = $2, supplier_stock = $3, last_error = $4
                   FROM shop_supplies old
                  WHERE s.product_id = $1 AND old.product_id = s.product_id
                  RETURNING old.last_error",
            )
            .bind(product_id)
            .bind(cents(*cost_cents))
            .bind(stock.map(|s| s.max(0)))
            .bind(out.then_some("out_of_stock"))
            .fetch_optional(&mut *tx)
            .await?
            .flatten();
            let price = target
                .supplier
                .keep_prices
                .then(|| target.supplier.price(*cost_cents, target.shipping_cents));
            // Hidden by the check: show again once it's back.
            let show_again = !out && matches!(was.as_deref(), Some("out_of_stock" | "gone"));
            sqlx::query(
                "UPDATE shop_products SET
                    price_minor = coalesce($2, price_minor),
                    active = CASE WHEN $3 THEN false WHEN $4 THEN true ELSE active END,
                    updated_at = now()
                  WHERE id = $1",
            )
            .bind(product_id)
            .bind(price)
            .bind(out)
            .bind(show_again)
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// Records why a product's check failed (it is tried again tomorrow).
///
/// # Errors
/// Database errors.
pub async fn check_failed(
    pool: &PgPool,
    tenant_id: Uuid,
    product_id: Uuid,
    code: &str,
) -> Result<(), TenancyError> {
    let mut tx = context::scoped(pool, Uuid::nil(), Some(tenant_id)).await?;
    sqlx::query("UPDATE shop_supplies SET last_error = $2 WHERE product_id = $1")
        .bind(product_id)
        .bind(code.chars().take(100).collect::<String>())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prices_round_up_to_ten_taka() {
        // ($3.00 + $2.00) × ৳122.50 × 1.40 = ৳857.50 → ৳860.
        assert_eq!(price_minor(300, 200, 12_250, 40), 86_000);
        // Exactly ৳850 stays.
        assert_eq!(price_minor(500, 0, 17_000, 0), 85_000);
        // Never below ৳10.
        assert_eq!(price_minor(0, 0, 12_250, 40), 1_000);
        assert_eq!(dollars(325), "3.25");
        assert_eq!(dollars(5), "0.05");
    }
}
