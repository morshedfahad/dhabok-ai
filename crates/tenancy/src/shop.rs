//! Shop (module `shop`): an organization's products, its public storefront
//! and the orders buyers place there.
//!
//! Who may do what (any workspace role giving it counts):
//! - `shop.read`: see the shop, products and orders;
//! - `shop.orders`: move orders along (confirm, ship, deliver, cancel) and
//!   mark cash payments as received;
//! - `shop.manage`: products, settings and payment keys.
//!
//! Buyers aren't signed in: the storefront is found from the shop's public
//! key, and an order from its buyer link, then everything runs inside that
//! organization. Payment keys are sealed by the API; this module stores the
//! sealed bytes only.

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgPool, Postgres, Row as _, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::access::{Access, Permission};
use crate::audit::{self, Event};
use crate::context::{self, RequestMeta};
use crate::error::TenancyError;
use crate::modules::{keys, require_module};
use crate::tenants::require_member;

// ---------- money ----------

/// Minor units (poisha) of a price written as `120`, `120.5` or `120.50`
/// (up to 9,999,999.99); `None` otherwise. Zero is allowed (`allow_zero`).
#[must_use]
pub fn to_minor(price: &str, allow_zero: bool) -> Option<i64> {
    let price = price.trim();
    let (int, frac) = price.split_once('.').unwrap_or((price, ""));
    if int.is_empty()
        || int.len() > 7
        || frac.len() > 2
        || !int.bytes().all(|b| b.is_ascii_digit())
        || !frac.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let minor = int.parse::<i64>().ok()? * 100 + format!("{frac:0<2}").parse::<i64>().ok()?;
    (allow_zero || minor > 0).then_some(minor)
}

/// `12050` → `"120.50"`.
#[must_use]
pub fn from_minor(minor: i64) -> String {
    format!("{}.{:02}", minor / 100, minor % 100)
}

// ---------- rights ----------

/// What the caller may do.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, ToSchema)]
pub struct ShopRights {
    pub read: bool,
    pub orders: bool,
    pub manage: bool,
}

fn rights(access: &Access) -> ShopRights {
    let has = |p| access.workspaces_with(p).is_none_or(|ws| !ws.is_empty());
    ShopRights {
        read: has(Permission::ShopRead),
        orders: has(Permission::ShopOrders),
        manage: has(Permission::ShopManage),
    }
}

async fn open(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<(Transaction<'static, Postgres>, ShopRights), TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    require_module(&mut tx, tenant_id, keys::SHOP).await?;
    let r = rights(&access);
    if !r.read {
        return Err(TenancyError::Forbidden);
    }
    Ok((tx, r))
}

/// The sealing context of a shop's payment keys (`sslcommerz` or `bkash`).
#[must_use]
pub fn secret_context(tenant_id: Uuid, provider: &str) -> String {
    format!("shop_payment:{tenant_id}:{provider}")
}

// ---------- settings ----------

/// The shop's settings. Payment secrets are never returned.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ShopView {
    pub name: String,
    pub about: String,
    /// The storefront is at `/shop/<public_key>`.
    pub public_key: String,
    /// The storefront takes orders.
    pub open: bool,
    /// Taka, e.g. `"60.00"`.
    pub delivery_fee: String,
    pub contact_phone: String,
    pub cod_enabled: bool,
    pub sslcommerz_enabled: bool,
    pub sslcommerz_sandbox: bool,
    pub sslcommerz_store_id: Option<String>,
    pub has_sslcommerz_secret: bool,
    pub bkash_enabled: bool,
    pub bkash_sandbox: bool,
    pub bkash_app_key: Option<String>,
    pub has_bkash_secret: bool,
}

const SHOP_SELECT: &str = "SELECT name, about, public_key, open, delivery_fee_minor, contact_phone,
        cod_enabled, sslcommerz_enabled, sslcommerz_sandbox, sslcommerz_store_id,
        sslcommerz_sealed IS NOT NULL, bkash_enabled, bkash_sandbox, bkash_app_key,
        bkash_sealed IS NOT NULL
   FROM shops WHERE tenant_id = $1";

fn shop_view(r: &sqlx::postgres::PgRow) -> Result<ShopView, sqlx::Error> {
    Ok(ShopView {
        name: r.try_get(0)?,
        about: r.try_get(1)?,
        public_key: r.try_get(2)?,
        open: r.try_get(3)?,
        delivery_fee: from_minor(r.try_get(4)?),
        contact_phone: r.try_get(5)?,
        cod_enabled: r.try_get(6)?,
        sslcommerz_enabled: r.try_get(7)?,
        sslcommerz_sandbox: r.try_get(8)?,
        sslcommerz_store_id: r.try_get(9)?,
        has_sslcommerz_secret: r.try_get(10)?,
        bkash_enabled: r.try_get(11)?,
        bkash_sandbox: r.try_get(12)?,
        bkash_app_key: r.try_get(13)?,
        has_bkash_secret: r.try_get(14)?,
    })
}

async fn shop_of(
    tx: &mut Transaction<'static, Postgres>,
    tenant_id: Uuid,
) -> Result<Option<ShopView>, TenancyError> {
    let row = sqlx::query(SHOP_SELECT)
        .bind(tenant_id)
        .fetch_optional(&mut **tx)
        .await?;
    Ok(row.as_ref().map(shop_view).transpose()?)
}

/// The Shop page: rights, settings (`None` before it is set up), products
/// and how many orders are new.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ShopPage {
    pub rights: ShopRights,
    pub shop: Option<ShopView>,
    pub products: Vec<ProductView>,
    pub new_orders: i64,
    /// Shopify and WooCommerce stores kept in step.
    pub connections: Vec<ConnectionView>,
    /// Dropshipping suppliers (CJ Dropshipping).
    pub suppliers: Vec<crate::dropship::SupplierView>,
}

/// The Shop page. Needs `shop.read`.
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`, database errors.
pub async fn page(pool: &PgPool, actor: Uuid, tenant_id: Uuid) -> Result<ShopPage, TenancyError> {
    let (mut tx, r) = open(pool, actor, tenant_id).await?;
    let shop = shop_of(&mut tx, tenant_id).await?;
    let products = products_in(&mut tx).await?;
    let new_orders: i64 =
        sqlx::query_scalar("SELECT count(*) FROM shop_orders WHERE status = 'new'")
            .fetch_one(&mut *tx)
            .await?;
    let connections = connections_in(&mut tx).await?;
    let suppliers = crate::dropship::suppliers_in(&mut tx).await?;
    tx.commit().await?;
    Ok(ShopPage {
        rights: r,
        shop,
        products,
        new_orders,
        connections,
        suppliers,
    })
}

/// New settings. Secrets are passed separately, sealed.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ShopUpdate {
    pub name: String,
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub open: bool,
    /// Taka, e.g. `"60"`.
    #[serde(default)]
    pub delivery_fee: String,
    #[serde(default)]
    pub contact_phone: String,
    #[serde(default)]
    pub cod_enabled: bool,
    #[serde(default)]
    pub sslcommerz_enabled: bool,
    #[serde(default = "yes")]
    pub sslcommerz_sandbox: bool,
    #[serde(default)]
    pub sslcommerz_store_id: Option<String>,
    /// Leave empty to keep the saved one.
    #[serde(default)]
    pub sslcommerz_store_password: Option<String>,
    #[serde(default)]
    pub bkash_enabled: bool,
    #[serde(default = "yes")]
    pub bkash_sandbox: bool,
    #[serde(default)]
    pub bkash_app_key: Option<String>,
    /// Leave empty to keep the saved ones.
    #[serde(default)]
    pub bkash_app_secret: Option<String>,
    #[serde(default)]
    pub bkash_username: Option<String>,
    #[serde(default)]
    pub bkash_password: Option<String>,
}

const fn yes() -> bool {
    true
}

/// Sealed secrets to save with an update (`None`: keep what is saved).
#[derive(Clone, Debug, Default)]
pub struct SealedSecrets {
    pub sslcommerz: Option<Vec<u8>>,
    pub bkash: Option<Vec<u8>>,
}

fn trimmed(v: Option<&String>) -> Option<String> {
    v.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

fn plain_key(v: &str) -> bool {
    (3..=100).contains(&v.len())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Saves the settings (creating the shop the first time). Needs
/// `shop.manage`.
///
/// # Errors
/// `Validation` (`name`, `delivery_fee`, `contact_phone`, `about`,
/// `sslcommerz_store_id`, `sslcommerz_store_password`, `bkash_app_key`,
/// `bkash_app_secret`, `cod_enabled: no_payment_method`); `Forbidden`.
pub async fn update(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    input: &ShopUpdate,
    secrets: &SealedSecrets,
    meta: &RequestMeta,
) -> Result<ShopView, TenancyError> {
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > 120 {
        return Err(TenancyError::field("name", "invalid"));
    }
    if input.about.chars().count() > 2000 {
        return Err(TenancyError::field("about", "too_long"));
    }
    let fee = if input.delivery_fee.trim().is_empty() {
        0
    } else {
        to_minor(&input.delivery_fee, true)
            .ok_or_else(|| TenancyError::field("delivery_fee", "invalid"))?
    };
    if input.contact_phone.chars().count() > 40 {
        return Err(TenancyError::field("contact_phone", "invalid"));
    }
    let store_id = trimmed(input.sslcommerz_store_id.as_ref());
    if store_id.as_deref().is_some_and(|s| !plain_key(s)) {
        return Err(TenancyError::field("sslcommerz_store_id", "invalid"));
    }
    let app_key = trimmed(input.bkash_app_key.as_ref());
    if app_key.as_deref().is_some_and(|s| s.len() > 200) {
        return Err(TenancyError::field("bkash_app_key", "invalid"));
    }
    if !(input.cod_enabled || input.sslcommerz_enabled || input.bkash_enabled) {
        return Err(TenancyError::field("cod_enabled", "no_payment_method"));
    }
    let (mut tx, r) = open(pool, actor, tenant_id).await?;
    if !r.manage {
        return Err(TenancyError::Forbidden);
    }
    let current = shop_of(&mut tx, tenant_id).await?;
    let has_ssl =
        secrets.sslcommerz.is_some() || current.as_ref().is_some_and(|c| c.has_sslcommerz_secret);
    let has_bkash = secrets.bkash.is_some() || current.as_ref().is_some_and(|c| c.has_bkash_secret);
    if input.sslcommerz_enabled && (store_id.is_none() || !has_ssl) {
        return Err(TenancyError::field(
            if store_id.is_none() {
                "sslcommerz_store_id"
            } else {
                "sslcommerz_store_password"
            },
            "required",
        ));
    }
    if input.bkash_enabled && (app_key.is_none() || !has_bkash) {
        return Err(TenancyError::field(
            if app_key.is_none() {
                "bkash_app_key"
            } else {
                "bkash_app_secret"
            },
            "required",
        ));
    }
    sqlx::query(
        "INSERT INTO shops (tenant_id, name, about, public_key, open, delivery_fee_minor,
                            contact_phone, cod_enabled, sslcommerz_enabled, sslcommerz_sandbox,
                            sslcommerz_store_id, sslcommerz_sealed, bkash_enabled, bkash_sandbox,
                            bkash_app_key, bkash_sealed)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16)
         ON CONFLICT (tenant_id) DO UPDATE SET
            name = EXCLUDED.name, about = EXCLUDED.about, open = EXCLUDED.open,
            delivery_fee_minor = EXCLUDED.delivery_fee_minor,
            contact_phone = EXCLUDED.contact_phone, cod_enabled = EXCLUDED.cod_enabled,
            sslcommerz_enabled = EXCLUDED.sslcommerz_enabled,
            sslcommerz_sandbox = EXCLUDED.sslcommerz_sandbox,
            sslcommerz_store_id = EXCLUDED.sslcommerz_store_id,
            sslcommerz_sealed = coalesce(EXCLUDED.sslcommerz_sealed, shops.sslcommerz_sealed),
            bkash_enabled = EXCLUDED.bkash_enabled, bkash_sandbox = EXCLUDED.bkash_sandbox,
            bkash_app_key = EXCLUDED.bkash_app_key,
            bkash_sealed = coalesce(EXCLUDED.bkash_sealed, shops.bkash_sealed),
            updated_at = now()",
    )
    .bind(tenant_id)
    .bind(name)
    .bind(input.about.trim())
    .bind(identity::token::generate().plain)
    .bind(input.open)
    .bind(fee)
    .bind(input.contact_phone.trim())
    .bind(input.cod_enabled)
    .bind(input.sslcommerz_enabled)
    .bind(input.sslcommerz_sandbox)
    .bind(&store_id)
    .bind(&secrets.sslcommerz)
    .bind(input.bkash_enabled)
    .bind(input.bkash_sandbox)
    .bind(&app_key)
    .bind(&secrets.bkash)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: None,
            actor_user_id: Some(actor),
            action: "shop.settings.updated",
            target_type: "shop",
            target_id: None,
            metadata: json!({
                "open": input.open,
                "cod": input.cod_enabled,
                "sslcommerz": input.sslcommerz_enabled,
                "bkash": input.bkash_enabled,
                "sslcommerz_secret_changed": secrets.sslcommerz.is_some(),
                "bkash_secret_changed": secrets.bkash.is_some(),
            }),
        },
        meta,
    )
    .await?;
    let view = shop_of(&mut tx, tenant_id)
        .await?
        .ok_or(TenancyError::NotFound)?;
    tx.commit().await?;
    Ok(view)
}

// ---------- products ----------

/// A product, as the organization sees it.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ProductView {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    /// Taka, e.g. `"450.00"`.
    pub price: String,
    /// `None`: not counted.
    pub stock: Option<i32>,
    pub active: bool,
    pub has_image: bool,
    /// `dhabok`, `shopify` or `woocommerce`.
    pub source: String,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    /// Sent by a dropshipping supplier: its cost and shipping.
    pub supply: Option<crate::dropship::SupplyView>,
}

static PRODUCT_SELECT: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    format!(
        "SELECT p.id, p.name, p.description, p.price_minor, p.stock, p.active,
            p.image_key IS NOT NULL, p.source, p.updated_at, {}
       FROM shop_products p LEFT JOIN shop_supplies s ON s.product_id = p.id",
        crate::dropship::SUPPLY_COLUMNS
    )
});

fn product_view(r: &sqlx::postgres::PgRow) -> Result<ProductView, sqlx::Error> {
    Ok(ProductView {
        id: r.try_get(0)?,
        name: r.try_get(1)?,
        description: r.try_get(2)?,
        price: from_minor(r.try_get(3)?),
        stock: r.try_get(4)?,
        active: r.try_get(5)?,
        has_image: r.try_get(6)?,
        source: r.try_get(7)?,
        updated_at: r.try_get(8)?,
        supply: crate::dropship::supply_view(r, 9)?,
    })
}

async fn products_in(
    tx: &mut Transaction<'static, Postgres>,
) -> Result<Vec<ProductView>, TenancyError> {
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{} ORDER BY p.active DESC, p.created_at DESC LIMIT 500",
        *PRODUCT_SELECT
    )))
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.iter().map(product_view).collect::<Result<_, _>>()?)
}

/// A new or changed product.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ProductInput {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// Taka, e.g. `"450"`.
    pub price: String,
    /// Leave out when stock isn't counted.
    #[serde(default)]
    pub stock: Option<i32>,
    #[serde(default = "yes")]
    pub active: bool,
}

fn check_product(input: &ProductInput) -> Result<(String, i64), TenancyError> {
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > 200 {
        return Err(TenancyError::field("name", "invalid"));
    }
    if input.description.chars().count() > 5000 {
        return Err(TenancyError::field("description", "too_long"));
    }
    let price =
        to_minor(&input.price, false).ok_or_else(|| TenancyError::field("price", "invalid"))?;
    if input.stock.is_some_and(|s| !(0..=1_000_000).contains(&s)) {
        return Err(TenancyError::field("stock", "invalid"));
    }
    Ok((name.to_owned(), price))
}

/// The organization's transaction for someone with `shop.manage`.
pub(crate) async fn manage_tx(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<Transaction<'static, Postgres>, TenancyError> {
    let (tx, r) = open(pool, actor, tenant_id).await?;
    if !r.manage {
        return Err(TenancyError::Forbidden);
    }
    Ok(tx)
}

pub(crate) async fn product_in(
    tx: &mut Transaction<'static, Postgres>,
    id: Uuid,
) -> Result<ProductView, TenancyError> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{} WHERE p.id = $1",
        *PRODUCT_SELECT
    )))
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(TenancyError::NotFound)?;
    Ok(product_view(&row)?)
}

/// Adds a product. Needs `shop.manage`.
///
/// # Errors
/// `Validation` (`name`, `description`, `price`, `stock`); `Forbidden`.
pub async fn create_product(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    input: &ProductInput,
) -> Result<ProductView, TenancyError> {
    let (name, price) = check_product(input)?;
    let mut tx = manage_tx(pool, actor, tenant_id).await?;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO shop_products (id, tenant_id, name, description, price_minor, stock, active)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(&name)
    .bind(input.description.trim())
    .bind(price)
    .bind(input.stock)
    .bind(input.active)
    .execute(&mut *tx)
    .await?;
    let view = product_in(&mut tx, id).await?;
    tx.commit().await?;
    Ok(view)
}

/// Changes a product. Needs `shop.manage`.
///
/// # Errors
/// As [`create_product`]; `NotFound`.
pub async fn update_product(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    id: Uuid,
    input: &ProductInput,
) -> Result<ProductView, TenancyError> {
    let (name, price) = check_product(input)?;
    let mut tx = manage_tx(pool, actor, tenant_id).await?;
    let done = sqlx::query(
        "UPDATE shop_products SET name = $2, description = $3, price_minor = $4, stock = $5,
                active = $6, updated_at = now()
          WHERE id = $1",
    )
    .bind(id)
    .bind(&name)
    .bind(input.description.trim())
    .bind(price)
    .bind(input.stock)
    .bind(input.active)
    .execute(&mut *tx)
    .await?;
    if done.rows_affected() == 0 {
        return Err(TenancyError::NotFound);
    }
    let view = product_in(&mut tx, id).await?;
    tx.commit().await?;
    Ok(view)
}

/// Removes a product (orders keep their copy); returns its picture's
/// storage key, to delete. Needs `shop.manage`.
///
/// # Errors
/// `NotFound`, `Forbidden`.
pub async fn delete_product(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    id: Uuid,
) -> Result<Option<String>, TenancyError> {
    let mut tx = manage_tx(pool, actor, tenant_id).await?;
    let key: Option<Option<String>> =
        sqlx::query_scalar("DELETE FROM shop_products WHERE id = $1 RETURNING image_key")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let key = key.ok_or(TenancyError::NotFound)?;
    tx.commit().await?;
    Ok(key)
}

/// Sets a product's picture (already stored); returns the old picture's
/// storage key, to delete. Needs `shop.manage`.
///
/// # Errors
/// `NotFound`, `Forbidden`.
pub async fn set_image(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    id: Uuid,
    image: (&str, &str),
) -> Result<Option<String>, TenancyError> {
    let mut tx = manage_tx(pool, actor, tenant_id).await?;
    let old: Option<Option<String>> =
        sqlx::query_scalar("SELECT image_key FROM shop_products WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let old = old.ok_or(TenancyError::NotFound)?;
    sqlx::query(
        "UPDATE shop_products SET image_key = $2, image_type = $3, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(image.0)
    .bind(image.1)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(old)
}

/// A product's picture for the organization: storage key and type. Needs
/// `shop.read`.
///
/// # Errors
/// `NotFound`, `Forbidden`.
pub async fn image(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    id: Uuid,
) -> Result<(String, String), TenancyError> {
    let (mut tx, _) = open(pool, actor, tenant_id).await?;
    let row: Option<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT image_key, image_type FROM shop_products WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    tx.commit().await?;
    match row {
        Some((Some(k), Some(t))) => Ok((k, t)),
        _ => Err(TenancyError::NotFound),
    }
}

// ---------- orders ----------

/// One line of an order.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct OrderItem {
    pub product_id: Option<Uuid>,
    pub name: String,
    pub price: String,
    pub quantity: i32,
}

/// An order, as the organization sees it.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct OrderView {
    pub id: Uuid,
    pub number: i64,
    pub buyer_name: String,
    pub buyer_phone: String,
    pub buyer_email: Option<String>,
    pub address: String,
    /// The buyer's city and postcode, when given.
    pub city: Option<String>,
    pub zip: Option<String>,
    pub note: String,
    pub items: Vec<OrderItem>,
    pub subtotal: String,
    pub delivery: String,
    pub total: String,
    /// `cod`, `sslcommerz` or `bkash`.
    pub payment_method: String,
    /// `unpaid`, `paid` or `failed`.
    pub payment_status: String,
    pub payment_reference: Option<String>,
    /// `new`, `confirmed`, `shipped`, `delivered` or `cancelled`.
    pub status: String,
    #[serde(with = "time::serde::rfc3339::option")]
    pub paid_at: Option<OffsetDateTime>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// How many lines a dropshipping supplier sends.
    pub supplied_lines: i64,
    /// The order as sent to the supplier, once it is.
    pub supplier_order: Option<crate::dropship::SupplierOrderView>,
}

const ORDER_SELECT: &str = "SELECT id, number, buyer_name, buyer_phone, buyer_email, address, note,
        subtotal_minor, delivery_minor, total_minor, payment_method, payment_status,
        payment_reference, status, paid_at, created_at, city, zip FROM shop_orders";

async fn orders_where(
    tx: &mut Transaction<'static, Postgres>,
    filter: &'static str,
    bind: Option<Uuid>,
) -> Result<Vec<OrderView>, TenancyError> {
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!("{ORDER_SELECT} {filter}")))
        .bind(bind)
        .fetch_all(&mut **tx)
        .await?;
    let ids: Vec<Uuid> = rows
        .iter()
        .map(|r| r.try_get::<Uuid, _>(0))
        .collect::<Result<_, _>>()?;
    let items: Vec<(Uuid, Option<Uuid>, String, i64, i32)> = sqlx::query_as(
        "SELECT order_id, product_id, name, price_minor, quantity FROM shop_order_items
          WHERE order_id = ANY($1) ORDER BY order_id, line",
    )
    .bind(&ids)
    .fetch_all(&mut **tx)
    .await?;
    let (sent, supplied) = crate::dropship::order_supply(tx, &ids).await?;
    rows.iter()
        .map(|r| {
            let id: Uuid = r.try_get(0)?;
            Ok(OrderView {
                id,
                number: r.try_get(1)?,
                buyer_name: r.try_get(2)?,
                buyer_phone: r.try_get(3)?,
                buyer_email: r.try_get(4)?,
                address: r.try_get(5)?,
                city: r.try_get(16)?,
                zip: r.try_get(17)?,
                note: r.try_get(6)?,
                items: items
                    .iter()
                    .filter(|i| i.0 == id)
                    .map(|i| OrderItem {
                        product_id: i.1,
                        name: i.2.clone(),
                        price: from_minor(i.3),
                        quantity: i.4,
                    })
                    .collect(),
                subtotal: from_minor(r.try_get(7)?),
                delivery: from_minor(r.try_get(8)?),
                total: from_minor(r.try_get(9)?),
                payment_method: r.try_get(10)?,
                payment_status: r.try_get(11)?,
                payment_reference: r.try_get(12)?,
                status: r.try_get(13)?,
                paid_at: r.try_get(14)?,
                created_at: r.try_get(15)?,
                supplied_lines: supplied.iter().find(|s| s.0 == id).map_or(0, |s| s.1),
                supplier_order: sent.iter().find(|s| s.0 == id).map(|s| s.1.clone()),
            })
        })
        .collect::<Result<_, sqlx::Error>>()
        .map_err(Into::into)
}

/// Orders, latest first (the last 200). Needs `shop.read`.
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`.
pub async fn orders(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<Vec<OrderView>, TenancyError> {
    let (mut tx, _) = open(pool, actor, tenant_id).await?;
    let list = orders_where(
        &mut tx,
        "WHERE $1::uuid IS NULL ORDER BY created_at DESC LIMIT 200",
        None,
    )
    .await?;
    tx.commit().await?;
    Ok(list)
}

/// A change to an order.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct OrderUpdate {
    /// `confirmed`, `shipped`, `delivered` or `cancelled`.
    #[serde(default)]
    pub status: Option<String>,
    /// Cash on delivery received.
    #[serde(default)]
    pub paid: bool,
}

/// Moves an order along, or marks cash on delivery as received. Cancelling
/// puts counted stock back. Needs `shop.orders`.
///
/// # Errors
/// `Validation` (`status`); `Conflict("order_closed")` for a cancelled or
/// delivered order; `NotFound`, `Forbidden`.
pub async fn update_order(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    id: Uuid,
    input: &OrderUpdate,
    meta: &RequestMeta,
) -> Result<OrderView, TenancyError> {
    let next = input.status.as_deref();
    if next.is_some_and(|s| !matches!(s, "confirmed" | "shipped" | "delivered" | "cancelled")) {
        return Err(TenancyError::field("status", "invalid"));
    }
    let (mut tx, r) = open(pool, actor, tenant_id).await?;
    if !r.orders {
        return Err(TenancyError::Forbidden);
    }
    let (status, method, payment): (String, String, String) = sqlx::query_as(
        "SELECT status, payment_method, payment_status FROM shop_orders WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(TenancyError::NotFound)?;
    if matches!(status.as_str(), "cancelled" | "delivered") && next.is_some() {
        return Err(TenancyError::Conflict("order_closed"));
    }
    if let Some(next) = next {
        sqlx::query("UPDATE shop_orders SET status = $2, updated_at = now() WHERE id = $1")
            .bind(id)
            .bind(next)
            .execute(&mut *tx)
            .await?;
        if next == "cancelled" {
            sqlx::query(
                "UPDATE shop_products p SET stock = p.stock + i.quantity, updated_at = now()
                   FROM shop_order_items i
                  WHERE i.order_id = $1 AND i.product_id = p.id AND p.stock IS NOT NULL",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
    }
    if input.paid && method == "cod" && payment != "paid" {
        sqlx::query(
            "UPDATE shop_orders SET payment_status = 'paid', paid_at = now(), updated_at = now()
              WHERE id = $1",
        )
        .bind(id)
        .execute(&mut *tx)
        .await?;
    }
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: None,
            actor_user_id: Some(actor),
            action: "shop.order.updated",
            target_type: "shop_order",
            target_id: Some(id.to_string()),
            metadata: json!({ "status": next, "cash_received": input.paid }),
        },
        meta,
    )
    .await?;
    let view = orders_where(&mut tx, "WHERE id = $1", Some(id))
        .await?
        .pop()
        .ok_or(TenancyError::NotFound)?;
    tx.commit().await?;
    Ok(view)
}

// ---------- the public storefront ----------

fn plain_token(key: &str) -> bool {
    (20..=64).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The organization's transaction for a buyer (no session), when the shop
/// module is on.
async fn buyer_tx(
    pool: &PgPool,
    tenant: Option<Uuid>,
) -> Result<(Transaction<'static, Postgres>, Uuid), TenancyError> {
    let tenant_id = tenant.ok_or(TenancyError::NotFound)?;
    let mut tx = context::scoped(pool, Uuid::nil(), Some(tenant_id)).await?;
    let enabled = crate::modules::enabled(&mut tx, tenant_id).await?;
    if !enabled.iter().any(|k| k == keys::SHOP) {
        return Err(TenancyError::NotFound);
    }
    Ok((tx, tenant_id))
}

async fn by_key(
    pool: &PgPool,
    key: &str,
) -> Result<(Transaction<'static, Postgres>, Uuid), TenancyError> {
    if !plain_token(key) {
        return Err(TenancyError::NotFound);
    }
    let tenant: Option<Uuid> = sqlx::query_scalar("SELECT shop_tenant($1)")
        .bind(key)
        .fetch_one(pool)
        .await?;
    buyer_tx(pool, tenant).await
}

/// A product on the storefront.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct PublicProduct {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub price: String,
    /// In stock (or not counted).
    pub available: bool,
    /// How many are left, when counted.
    pub stock: Option<i32>,
    pub has_image: bool,
}

/// The storefront.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct Storefront {
    pub name: String,
    pub about: String,
    pub contact_phone: String,
    /// Taking orders.
    pub open: bool,
    pub currency: String,
    pub delivery_fee: String,
    /// `cod`, `sslcommerz`, `bkash`: the ways buyers can pay.
    pub payment_methods: Vec<String>,
    pub products: Vec<PublicProduct>,
}

/// The storefront for its public key.
///
/// # Errors
/// `NotFound` (unknown key, module off).
pub async fn storefront(pool: &PgPool, key: &str) -> Result<Storefront, TenancyError> {
    let (mut tx, tenant_id) = by_key(pool, key).await?;
    let shop = shop_of(&mut tx, tenant_id)
        .await?
        .ok_or(TenancyError::NotFound)?;
    let rows: Vec<(Uuid, String, String, i64, Option<i32>, bool)> = sqlx::query_as(
        "SELECT id, name, description, price_minor, stock, image_key IS NOT NULL
           FROM shop_products WHERE active ORDER BY created_at DESC LIMIT 500",
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Storefront {
        payment_methods: methods(&shop),
        name: shop.name,
        about: shop.about,
        contact_phone: shop.contact_phone,
        open: shop.open,
        currency: "BDT".to_owned(),
        delivery_fee: shop.delivery_fee,
        products: rows
            .into_iter()
            .map(
                |(id, name, description, price, stock, has_image)| PublicProduct {
                    id,
                    name,
                    description,
                    price: from_minor(price),
                    available: stock.is_none_or(|s| s > 0),
                    stock,
                    has_image,
                },
            )
            .collect(),
    })
}

fn methods(shop: &ShopView) -> Vec<String> {
    [
        ("cod", shop.cod_enabled),
        ("sslcommerz", shop.sslcommerz_enabled),
        ("bkash", shop.bkash_enabled),
    ]
    .into_iter()
    .filter(|(_, on)| *on)
    .map(|(m, _)| m.to_owned())
    .collect()
}

/// A storefront product's picture: storage key and type.
///
/// # Errors
/// `NotFound`.
pub async fn public_image(
    pool: &PgPool,
    key: &str,
    product_id: Uuid,
) -> Result<(String, String), TenancyError> {
    let (mut tx, _) = by_key(pool, key).await?;
    let row: Option<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT image_key, image_type FROM shop_products WHERE id = $1 AND active")
            .bind(product_id)
            .fetch_optional(&mut *tx)
            .await?;
    tx.commit().await?;
    match row {
        Some((Some(k), Some(t))) => Ok((k, t)),
        _ => Err(TenancyError::NotFound),
    }
}

/// One line a buyer orders.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct CartLine {
    pub product_id: Uuid,
    pub quantity: i32,
}

/// A buyer's order.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct PlaceOrder {
    pub name: String,
    pub phone: String,
    #[serde(default)]
    pub email: Option<String>,
    pub address: String,
    /// City and postcode: optional, but a dropshipping supplier needs the
    /// city to send the order on its own.
    #[serde(default)]
    pub city: Option<String>,
    #[serde(default)]
    pub zip: Option<String>,
    #[serde(default)]
    pub note: String,
    /// `cod`, `sslcommerz` or `bkash`.
    pub payment_method: String,
    pub items: Vec<CartLine>,
}

/// A placed order: the buyer's private link token and what to pay.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct PlacedOrder {
    pub id: Uuid,
    pub number: i64,
    pub buyer_token: String,
    pub total: String,
    pub payment_method: String,
}

fn opt_text(v: Option<&String>) -> Option<&str> {
    v.map(|s| s.trim()).filter(|s| !s.is_empty())
}

fn check_order(input: &PlaceOrder) -> Result<(), TenancyError> {
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > 120 {
        return Err(TenancyError::field("name", "invalid"));
    }
    let phone = input.phone.trim();
    let digits = phone.chars().filter(char::is_ascii_digit).count();
    if !(5..=20).contains(&digits)
        || phone.chars().count() > 40
        || !phone
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '+' | ' ' | '-' | '(' | ')'))
    {
        return Err(TenancyError::field("phone", "invalid"));
    }
    if let Some(e) = input
        .email
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty())
        && (e.len() > 254 || !e.contains('@') || e.contains(char::is_whitespace))
    {
        return Err(TenancyError::field("email", "invalid"));
    }
    let address = input.address.trim();
    if address.is_empty() || address.chars().count() > 1000 {
        return Err(TenancyError::field("address", "invalid"));
    }
    if opt_text(input.city.as_ref()).is_some_and(|c| c.chars().count() > 50) {
        return Err(TenancyError::field("city", "invalid"));
    }
    if opt_text(input.zip.as_ref()).is_some_and(|z| z.chars().count() > 20) {
        return Err(TenancyError::field("zip", "invalid"));
    }
    if input.note.chars().count() > 1000 {
        return Err(TenancyError::field("note", "too_long"));
    }
    if input.items.is_empty()
        || input.items.len() > 50
        || input.items.iter().any(|l| !(1..=999).contains(&l.quantity))
    {
        return Err(TenancyError::field("items", "invalid"));
    }
    Ok(())
}

/// Places an order on a storefront: checks the products and stock, takes
/// counted stock, and numbers the order.
///
/// # Errors
/// `Validation` (`name`, `phone`, `email`, `address`, `note`, `items`,
/// `items: unavailable`, `payment_method`); `Conflict("shop_closed")`;
/// `NotFound`.
pub async fn place_order(
    pool: &PgPool,
    key: &str,
    input: &PlaceOrder,
) -> Result<PlacedOrder, TenancyError> {
    check_order(input)?;
    let (mut tx, tenant_id) = by_key(pool, key).await?;
    // One order at a time per shop, so numbers don't clash.
    let shop = sqlx::query(sqlx::AssertSqlSafe(format!("{SHOP_SELECT} FOR UPDATE")))
        .bind(tenant_id)
        .fetch_optional(&mut *tx)
        .await?
        .as_ref()
        .map(shop_view)
        .transpose()?
        .ok_or(TenancyError::NotFound)?;
    if !shop.open {
        return Err(TenancyError::Conflict("shop_closed"));
    }
    if !methods(&shop).contains(&input.payment_method) {
        return Err(TenancyError::field("payment_method", "invalid"));
    }
    // The same product twice counts once, with the quantities added.
    let mut lines: Vec<(Uuid, i32)> = Vec::new();
    for l in &input.items {
        match lines.iter_mut().find(|(p, _)| *p == l.product_id) {
            Some(found) => found.1 = (found.1 + l.quantity).min(999),
            None => lines.push((l.product_id, l.quantity)),
        }
    }
    let ids: Vec<Uuid> = lines.iter().map(|l| l.0).collect();
    let products: Vec<(Uuid, String, i64, Option<i32>)> = sqlx::query_as(
        "SELECT id, name, price_minor, stock FROM shop_products
          WHERE id = ANY($1) AND active ORDER BY id FOR UPDATE",
    )
    .bind(&ids)
    .fetch_all(&mut *tx)
    .await?;
    let mut subtotal: i64 = 0;
    let mut priced = Vec::with_capacity(lines.len());
    for (product_id, quantity) in &lines {
        let Some(p) = products.iter().find(|p| p.0 == *product_id) else {
            return Err(TenancyError::field("items", "unavailable"));
        };
        if p.3.is_some_and(|s| s < *quantity) {
            return Err(TenancyError::field("items", "unavailable"));
        }
        subtotal += p.2 * i64::from(*quantity);
        priced.push((p.0, p.1.clone(), p.2, *quantity, p.3.is_some()));
    }
    if subtotal > 999_999_999 {
        return Err(TenancyError::field("items", "invalid"));
    }
    let delivery = to_minor(&shop.delivery_fee, true).unwrap_or(0);
    let number: i64 = sqlx::query_scalar("SELECT coalesce(max(number), 0) + 1 FROM shop_orders")
        .fetch_one(&mut *tx)
        .await?;
    let id = Uuid::now_v7();
    let token = identity::token::generate().plain;
    sqlx::query(
        "INSERT INTO shop_orders (id, tenant_id, number, buyer_token, buyer_name, buyer_phone,
                                  buyer_email, address, note, subtotal_minor, delivery_minor,
                                  total_minor, payment_method, city, zip)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(number)
    .bind(&token)
    .bind(input.name.trim())
    .bind(input.phone.trim())
    .bind(
        input
            .email
            .as_deref()
            .map(str::trim)
            .filter(|e| !e.is_empty()),
    )
    .bind(input.address.trim())
    .bind(input.note.trim())
    .bind(subtotal)
    .bind(delivery)
    .bind(subtotal + delivery)
    .bind(&input.payment_method)
    .bind(opt_text(input.city.as_ref()))
    .bind(opt_text(input.zip.as_ref()))
    .execute(&mut *tx)
    .await?;
    for (line, (product_id, name, price, quantity, counted)) in (1_i16..).zip(&priced) {
        sqlx::query(
            "INSERT INTO shop_order_items (order_id, tenant_id, line, product_id, name, price_minor, quantity)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(id)
        .bind(tenant_id)
        .bind(line)
        .bind(product_id)
        .bind(name)
        .bind(price)
        .bind(quantity)
        .execute(&mut *tx)
        .await?;
        if *counted {
            sqlx::query(
                "UPDATE shop_products SET stock = stock - $2, updated_at = now() WHERE id = $1",
            )
            .bind(product_id)
            .bind(quantity)
            .execute(&mut *tx)
            .await?;
        }
    }
    tx.commit().await?;
    Ok(PlacedOrder {
        id,
        number,
        buyer_token: token,
        total: from_minor(subtotal + delivery),
        payment_method: input.payment_method.clone(),
    })
}

/// An order, as its buyer sees it.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct BuyerOrder {
    pub number: i64,
    pub shop_name: String,
    pub shop_key: String,
    pub contact_phone: String,
    pub items: Vec<OrderItem>,
    pub subtotal: String,
    pub delivery: String,
    pub total: String,
    pub payment_method: String,
    pub payment_status: String,
    pub status: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    /// The parcel's tracking number, once the supplier ships it.
    pub track_number: Option<String>,
    pub tracking_url: Option<String>,
}

async fn by_token(
    pool: &PgPool,
    token: &str,
) -> Result<(Transaction<'static, Postgres>, Uuid, Uuid), TenancyError> {
    if !plain_token(token) {
        return Err(TenancyError::NotFound);
    }
    let tenant: Option<Uuid> = sqlx::query_scalar("SELECT shop_order_tenant(NULL, $1)")
        .bind(token)
        .fetch_one(pool)
        .await?;
    let (mut tx, tenant_id) = buyer_tx(pool, tenant).await?;
    let id: Uuid = sqlx::query_scalar("SELECT id FROM shop_orders WHERE buyer_token = $1")
        .bind(token)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(TenancyError::NotFound)?;
    Ok((tx, tenant_id, id))
}

/// The buyer's view of an order, from its private link.
///
/// # Errors
/// `NotFound`.
pub async fn buyer_order(pool: &PgPool, token: &str) -> Result<BuyerOrder, TenancyError> {
    let (mut tx, tenant_id, id) = by_token(pool, token).await?;
    let shop = shop_of(&mut tx, tenant_id)
        .await?
        .ok_or(TenancyError::NotFound)?;
    let o = orders_where(&mut tx, "WHERE id = $1", Some(id))
        .await?
        .pop()
        .ok_or(TenancyError::NotFound)?;
    tx.commit().await?;
    Ok(BuyerOrder {
        number: o.number,
        shop_name: shop.name,
        shop_key: shop.public_key,
        contact_phone: shop.contact_phone,
        items: o.items,
        subtotal: o.subtotal,
        delivery: o.delivery,
        total: o.total,
        payment_method: o.payment_method,
        payment_status: o.payment_status,
        status: o.status,
        created_at: o.created_at,
        track_number: o
            .supplier_order
            .as_ref()
            .and_then(|s| s.track_number.clone()),
        tracking_url: o.supplier_order.and_then(|s| s.tracking_url),
    })
}

/// One order. Needs `shop.read`.
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`.
pub async fn order(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    id: Uuid,
) -> Result<OrderView, TenancyError> {
    let (mut tx, _) = open(pool, actor, tenant_id).await?;
    let view = orders_where(&mut tx, "WHERE id = $1", Some(id))
        .await?
        .pop()
        .ok_or(TenancyError::NotFound)?;
    tx.commit().await?;
    Ok(view)
}

// ---------- online payment ----------

/// What the API needs to start or check an order's online payment.
#[derive(Clone, Debug)]
pub struct PaymentSetup {
    pub order_id: Uuid,
    pub tenant_id: Uuid,
    pub number: i64,
    pub buyer_token: String,
    pub shop_key: String,
    pub shop_name: String,
    pub total_minor: i64,
    pub items: u32,
    pub method: String,
    pub payment_status: String,
    pub status: String,
    pub session: Option<String>,
    pub buyer_name: String,
    pub buyer_phone: String,
    pub buyer_email: Option<String>,
    pub address: String,
    /// Store id, sandbox, sealed password.
    pub sslcommerz: Option<(String, bool, Vec<u8>)>,
    /// App key, sandbox, sealed secrets.
    pub bkash: Option<(String, bool, Vec<u8>)>,
}

/// An order's payment setup, by id (provider callbacks) or buyer token.
///
/// # Errors
/// `NotFound`.
pub async fn payment_setup(
    pool: &PgPool,
    order: Option<Uuid>,
    token: Option<&str>,
) -> Result<PaymentSetup, TenancyError> {
    if token.is_some_and(|t| !plain_token(t)) {
        return Err(TenancyError::NotFound);
    }
    let tenant: Option<Uuid> = sqlx::query_scalar("SELECT shop_order_tenant($1, $2)")
        .bind(order)
        .bind(token)
        .fetch_one(pool)
        .await?;
    let (mut tx, tenant_id) = buyer_tx(pool, tenant).await?;
    let row = sqlx::query(
        "SELECT o.id, o.number, o.buyer_token, s.public_key, s.name, o.total_minor,
                (SELECT count(*) FROM shop_order_items i WHERE i.order_id = o.id),
                o.payment_method, o.payment_status, o.status, o.payment_session,
                o.buyer_name, o.buyer_phone, o.buyer_email, o.address,
                s.sslcommerz_enabled, s.sslcommerz_store_id, s.sslcommerz_sandbox, s.sslcommerz_sealed,
                s.bkash_enabled, s.bkash_app_key, s.bkash_sandbox, s.bkash_sealed
           FROM shop_orders o JOIN shops s ON s.tenant_id = o.tenant_id
          WHERE ($1::uuid IS NOT NULL AND o.id = $1) OR ($2::text IS NOT NULL AND o.buyer_token = $2)",
    )
    .bind(order)
    .bind(token)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(TenancyError::NotFound)?;
    tx.commit().await?;
    let creds = |on: usize, id: usize, sandbox: usize, sealed: usize| {
        let on: bool = row.try_get(on).unwrap_or(false);
        let id: Option<String> = row.try_get(id).ok().flatten();
        let sealed: Option<Vec<u8>> = row.try_get(sealed).ok().flatten();
        match (on, id, sealed) {
            (true, Some(id), Some(sealed)) => {
                Some((id, row.try_get(sandbox).unwrap_or(true), sealed))
            }
            _ => None,
        }
    };
    let items: i64 = row.try_get(6)?;
    Ok(PaymentSetup {
        order_id: row.try_get(0)?,
        tenant_id,
        number: row.try_get(1)?,
        buyer_token: row.try_get(2)?,
        shop_key: row.try_get(3)?,
        shop_name: row.try_get(4)?,
        total_minor: row.try_get(5)?,
        items: u32::try_from(items).unwrap_or(1),
        method: row.try_get(7)?,
        payment_status: row.try_get(8)?,
        status: row.try_get(9)?,
        session: row.try_get(10)?,
        buyer_name: row.try_get(11)?,
        buyer_phone: row.try_get(12)?,
        buyer_email: row.try_get(13)?,
        address: row.try_get(14)?,
        sslcommerz: creds(15, 16, 17, 18),
        bkash: creds(19, 20, 21, 22),
    })
}

async fn order_tx(
    pool: &PgPool,
    tenant_id: Uuid,
) -> Result<Transaction<'static, Postgres>, TenancyError> {
    Ok(context::scoped(pool, Uuid::nil(), Some(tenant_id)).await?)
}

/// Keeps the provider's session id of a started payment (a failed payment
/// may be tried again).
///
/// # Errors
/// Database errors.
pub async fn set_session(
    pool: &PgPool,
    tenant_id: Uuid,
    order_id: Uuid,
    session: &str,
) -> Result<(), TenancyError> {
    let mut tx = order_tx(pool, tenant_id).await?;
    sqlx::query(
        "UPDATE shop_orders SET payment_session = $2, updated_at = now(),
                payment_status = CASE WHEN payment_status = 'failed' THEN 'unpaid' ELSE payment_status END
          WHERE id = $1 AND payment_status <> 'paid'",
    )
    .bind(order_id)
    .bind(session)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Records a payment the provider confirmed. It counts only when it is for
/// the whole total in taka; returns whether the order is now paid.
///
/// # Errors
/// Database errors.
pub async fn settle(
    pool: &PgPool,
    tenant_id: Uuid,
    order_id: Uuid,
    reference: &str,
    minor: i64,
    currency: &str,
) -> Result<bool, TenancyError> {
    let mut tx = order_tx(pool, tenant_id).await?;
    let done = sqlx::query(
        "UPDATE shop_orders SET payment_status = 'paid', paid_at = now(), payment_reference = $2,
                updated_at = now()
          WHERE id = $1 AND payment_status <> 'paid' AND total_minor = $3 AND $4 = 'BDT'",
    )
    .bind(order_id)
    .bind(reference.chars().take(200).collect::<String>())
    .bind(minor)
    .bind(currency)
    .execute(&mut *tx)
    .await?;
    let paid: bool =
        sqlx::query_scalar("SELECT payment_status = 'paid' FROM shop_orders WHERE id = $1")
            .bind(order_id)
            .fetch_one(&mut *tx)
            .await?;
    tx.commit().await?;
    if done.rows_affected() == 0 && !paid {
        tracing::warn!(%order_id, "a shop payment didn't match its order");
    }
    Ok(paid)
}

/// Marks an online payment as not gone through (unless it was paid).
///
/// # Errors
/// Database errors.
pub async fn payment_failed(
    pool: &PgPool,
    tenant_id: Uuid,
    order_id: Uuid,
) -> Result<(), TenancyError> {
    let mut tx = order_tx(pool, tenant_id).await?;
    sqlx::query(
        "UPDATE shop_orders SET payment_status = 'failed', updated_at = now()
          WHERE id = $1 AND payment_status = 'unpaid' AND payment_method <> 'cod'",
    )
    .bind(order_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

// ---------- Shopify and WooCommerce ----------

/// A store kept in step with the shop. Its secret is never returned.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ConnectionView {
    /// `shopify` or `woocommerce`.
    pub provider: String,
    pub store_url: String,
    /// WooCommerce's consumer key.
    pub api_key: Option<String>,
    pub enabled: bool,
    #[serde(with = "time::serde::rfc3339::option")]
    pub last_synced_at: Option<OffsetDateTime>,
    /// Why the last sync failed, or `None`.
    pub last_error: Option<String>,
    pub products_seen: i32,
}

type ConnectionRow = (
    String,
    String,
    Option<String>,
    bool,
    Option<OffsetDateTime>,
    Option<String>,
    i32,
);
type TargetRow = (Uuid, Uuid, String, String, Option<String>, Vec<u8>);

async fn connections_in(
    tx: &mut Transaction<'static, Postgres>,
) -> Result<Vec<ConnectionView>, TenancyError> {
    let rows: Vec<ConnectionRow> = sqlx::query_as(
        "SELECT provider, store_url, api_key, enabled, last_synced_at, last_error, products_seen
               FROM shop_connections ORDER BY provider",
    )
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| ConnectionView {
            provider: r.0,
            store_url: r.1,
            api_key: r.2,
            enabled: r.3,
            last_synced_at: r.4,
            last_error: r.5,
            products_seen: r.6,
        })
        .collect())
}

/// A connection to save. The API checks and normalises the address and
/// seals the secret.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ConnectionInput {
    /// Shopify: `name.myshopify.com`; WooCommerce: `https://shop.example.com`.
    pub store_url: String,
    /// WooCommerce's consumer key.
    #[serde(default)]
    pub api_key: Option<String>,
    /// Shopify's Admin API access token, or WooCommerce's consumer secret.
    /// Leave empty to keep the saved one.
    #[serde(default)]
    pub secret: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
}

/// Saves a store connection (normalised address, sealed secret or `None`
/// to keep it). A changed connection syncs again soon. Needs `shop.manage`.
///
/// # Errors
/// `Validation` (`secret: required` for a new one, `api_key`); `Forbidden`.
#[allow(clippy::too_many_arguments)]
pub async fn save_connection(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    provider: &str,
    store_url: &str,
    input: &ConnectionInput,
    sealed: Option<Vec<u8>>,
    meta: &RequestMeta,
) -> Result<ConnectionView, TenancyError> {
    let api_key = input
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty());
    if api_key.is_some_and(|k| k.len() > 200) || (provider == "woocommerce" && api_key.is_none()) {
        return Err(TenancyError::field("api_key", "required"));
    }
    let mut tx = manage_tx(pool, actor, tenant_id).await?;
    let exists: Option<bool> =
        sqlx::query_scalar("SELECT true FROM shop_connections WHERE provider = $1")
            .bind(provider)
            .fetch_optional(&mut *tx)
            .await?;
    if exists.is_none() && sealed.is_none() {
        return Err(TenancyError::field("secret", "required"));
    }
    sqlx::query(
        "INSERT INTO shop_connections (id, tenant_id, provider, store_url, api_key, secret_sealed, enabled)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (tenant_id, provider) DO UPDATE SET
            store_url = EXCLUDED.store_url, api_key = EXCLUDED.api_key,
            secret_sealed = CASE WHEN $8 THEN EXCLUDED.secret_sealed ELSE shop_connections.secret_sealed END,
            enabled = EXCLUDED.enabled, last_synced_at = NULL, last_error = NULL, updated_at = now()",
    )
    .bind(Uuid::now_v7())
    .bind(tenant_id)
    .bind(provider)
    .bind(store_url)
    .bind(api_key)
    .bind(sealed.clone().unwrap_or_default())
    .bind(input.enabled)
    .bind(sealed.is_some())
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: None,
            actor_user_id: Some(actor),
            action: "shop.connection.saved",
            target_type: "shop_connection",
            target_id: Some(provider.to_owned()),
            metadata: json!({ "store": store_url, "enabled": input.enabled, "secret_changed": sealed.is_some() }),
        },
        meta,
    )
    .await?;
    let view = connections_in(&mut tx)
        .await?
        .into_iter()
        .find(|c| c.provider == provider)
        .ok_or(TenancyError::NotFound)?;
    tx.commit().await?;
    Ok(view)
}

/// A connection to sync: id, provider, address, key and sealed secret.
#[derive(Clone, Debug)]
pub struct SyncTarget {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub provider: String,
    pub store_url: String,
    pub api_key: Option<String>,
    pub secret_sealed: Vec<u8>,
}

/// The saved connection, for "sync now". Needs `shop.manage`.
///
/// # Errors
/// `NotFound`, `Forbidden`.
pub async fn sync_target(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    provider: &str,
) -> Result<SyncTarget, TenancyError> {
    let mut tx = manage_tx(pool, actor, tenant_id).await?;
    let row: (Uuid, String, Option<String>, Vec<u8>) = sqlx::query_as(
        "SELECT id, store_url, api_key, secret_sealed FROM shop_connections WHERE provider = $1",
    )
    .bind(provider)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(TenancyError::NotFound)?;
    tx.commit().await?;
    Ok(SyncTarget {
        id: row.0,
        tenant_id,
        provider: provider.to_owned(),
        store_url: row.1,
        api_key: row.2,
        secret_sealed: row.3,
    })
}

/// Connections due a sync, across organizations (the worker).
///
/// # Errors
/// Database errors.
pub async fn claim_syncs(pool: &PgPool, limit: i32) -> Result<Vec<SyncTarget>, TenancyError> {
    let rows: Vec<TargetRow> = sqlx::query_as("SELECT * FROM claim_shop_syncs($1)")
        .bind(limit)
        .fetch_all(pool)
        .await?;
    Ok(rows
        .into_iter()
        .map(|r| SyncTarget {
            id: r.0,
            tenant_id: r.1,
            provider: r.2,
            store_url: r.3,
            api_key: r.4,
            secret_sealed: r.5,
        })
        .collect())
}

/// A product as the other store has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalProduct {
    pub external_id: String,
    pub name: String,
    pub description: String,
    pub price_minor: i64,
    /// `None`: the store doesn't count stock.
    pub stock: Option<i32>,
    /// On sale there.
    pub active: bool,
}

/// Adds or updates the store's products; products from that store it no
/// longer has are hidden (never deleted). Returns how many were kept.
///
/// # Errors
/// Database errors; `NotFound` when the shop module is off.
pub async fn apply_sync(
    pool: &PgPool,
    target: &SyncTarget,
    products: &[ExternalProduct],
) -> Result<usize, TenancyError> {
    let (mut tx, tenant_id) = buyer_tx(pool, Some(target.tenant_id)).await?;
    let mut seen: Vec<String> = Vec::with_capacity(products.len());
    for p in products {
        let name: String = p.name.trim().chars().take(200).collect();
        if name.is_empty()
            || p.external_id.is_empty()
            || p.external_id.len() > 200
            || !(1..=999_999_999).contains(&p.price_minor)
        {
            continue;
        }
        sqlx::query(
            "INSERT INTO shop_products (id, tenant_id, name, description, price_minor, stock, active,
                                        source, external_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
             ON CONFLICT (tenant_id, source, external_id) WHERE external_id IS NOT NULL DO UPDATE SET
                name = EXCLUDED.name, description = EXCLUDED.description,
                price_minor = EXCLUDED.price_minor, stock = EXCLUDED.stock,
                active = EXCLUDED.active, updated_at = now()",
        )
        .bind(Uuid::now_v7())
        .bind(tenant_id)
        .bind(&name)
        .bind(p.description.chars().take(5000).collect::<String>())
        .bind(p.price_minor)
        .bind(p.stock.map(|s| s.clamp(0, 1_000_000)))
        .bind(p.active)
        .bind(&target.provider)
        .bind(&p.external_id)
        .execute(&mut *tx)
        .await?;
        seen.push(p.external_id.clone());
    }
    sqlx::query(
        "UPDATE shop_products SET active = false, updated_at = now()
          WHERE source = $1 AND active AND NOT (external_id = ANY($2))",
    )
    .bind(&target.provider)
    .bind(&seen)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE shop_connections SET last_synced_at = now(), last_error = NULL,
                products_seen = $2, updated_at = now()
          WHERE id = $1",
    )
    .bind(target.id)
    .bind(i32::try_from(seen.len()).unwrap_or(i32::MAX))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(seen.len())
}

/// Records why a sync failed (products are left as they were).
///
/// # Errors
/// Database errors.
pub async fn sync_failed(
    pool: &PgPool,
    target: &SyncTarget,
    code: &str,
) -> Result<(), TenancyError> {
    let mut tx = context::scoped(pool, Uuid::nil(), Some(target.tenant_id)).await?;
    sqlx::query(
        "UPDATE shop_connections SET last_synced_at = now(), last_error = $2, updated_at = now()
          WHERE id = $1",
    )
    .bind(target.id)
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
    fn money_converts_exactly() {
        assert_eq!(to_minor("450", false), Some(45_000));
        assert_eq!(to_minor("0", false), None);
        assert_eq!(to_minor("0", true), Some(0));
        assert_eq!(to_minor("12.5", false), Some(1_250));
        assert_eq!(to_minor("1.234", false), None);
        assert_eq!(to_minor("-3", true), None);
        assert_eq!(from_minor(45_050), "450.50");
    }

    #[test]
    fn orders_are_checked() {
        let good = PlaceOrder {
            name: "Rahim".into(),
            phone: "+880 1711-000000".into(),
            email: None,
            address: "House 1, Road 2, Dhaka".into(),
            city: Some("Dhaka".into()),
            zip: None,
            note: String::new(),
            payment_method: "cod".into(),
            items: vec![CartLine {
                product_id: Uuid::nil(),
                quantity: 2,
            }],
        };
        assert!(check_order(&good).is_ok());
        let mut bad = good.clone();
        bad.phone = "call me".into();
        assert!(check_order(&bad).is_err());
        let mut bad = good.clone();
        bad.items.clear();
        assert!(check_order(&bad).is_err());
        let mut bad = good.clone();
        bad.city = Some("x".repeat(51));
        assert!(check_order(&bad).is_err());
        let mut bad = good;
        bad.items[0].quantity = 0;
        assert!(check_order(&bad).is_err());
    }
}
