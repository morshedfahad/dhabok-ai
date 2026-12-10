//! Markets (Admin → Markets): which markets' data sources are switched on,
//! the Finnhub key for US stocks, and the play money practice accounts start
//! with. Needs `admin.modules.read` / `admin.modules.manage`.

use infrastructure::crypto::SecretBox;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::types::Json;
use sqlx::{PgConnection, Postgres, Row as _, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;

use crate::RequestMeta;
use crate::access::{AdminPermission, PlatformAccess};
use crate::audit::{self, Actor};
use crate::error::AdminError;
use crate::modules::Localized;

const KEY_MAX: usize = 200;

fn key_context(market: &str) -> String {
    format!("market_source_key:{market}")
}

fn invalid(field: &'static str) -> AdminError {
    AdminError::Validation {
        field,
        code: "invalid",
    }
}

/// A market's data source, as staff see it (never the key).
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct MarketSourceView {
    pub market: String,
    /// `dse_site` (the exchange's public site; no key) or `finnhub` (needs a key).
    pub kind: String,
    #[schema(value_type = Object)]
    pub name: Localized,
    pub currency: String,
    pub enabled: bool,
    pub key_set: bool,
    pub practice_cash: String,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// Changes to a market's source.
#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct MarketSourceUpdate {
    pub enabled: bool,
    /// Play money a practice account starts with (whole units, 1 to 1,000,000,000).
    pub practice_cash: String,
    /// A new key (Finnhub); omit or leave empty to keep the saved one.
    #[serde(default)]
    pub api_key: Option<String>,
}

/// A switched-on source, with its key opened, for fetching prices.
#[derive(Clone)]
pub struct MarketSource {
    pub market: String,
    pub kind: String,
    pub api_key: Option<String>,
}

impl std::fmt::Debug for MarketSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MarketSource")
            .field("market", &self.market)
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// Every market's source.
///
/// # Errors
/// `Forbidden` without `admin.modules.read`; database errors.
pub async fn list(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<Vec<MarketSourceView>, AdminError> {
    access.require(AdminPermission::ModulesRead)?;
    let rows = sqlx::query(
        "SELECT market, kind, name, currency, enabled, key_sealed IS NOT NULL,
                trim_scale(practice_cash)::text, updated_at
           FROM market_sources ORDER BY sort_order, market",
    )
    .fetch_all(conn)
    .await?;
    rows.iter()
        .map(|r| {
            Ok(MarketSourceView {
                market: r.try_get(0)?,
                kind: r.try_get(1)?,
                name: r.try_get::<Json<Localized>, _>(2)?.0,
                currency: r.try_get(3)?,
                enabled: r.try_get(4)?,
                key_set: r.try_get(5)?,
                practice_cash: r.try_get(6)?,
                updated_at: r.try_get(7)?,
            })
        })
        .collect::<Result<_, sqlx::Error>>()
        .map_err(Into::into)
}

/// Changes a market's source. A source that needs a key can't be switched
/// on without one.
///
/// # Errors
/// `Forbidden` without `admin.modules.manage`; `NotFound`; `Validation`
/// (`practice_cash`, `api_key`); database errors.
pub async fn update(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    secrets: &SecretBox,
    market: &str,
    change: &MarketSourceUpdate,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::ModulesManage)?;
    let cash = change.practice_cash.trim();
    let cash_ok = !cash.is_empty()
        && cash.len() <= 10
        && cash.bytes().all(|b| b.is_ascii_digit())
        && cash
            .parse::<u64>()
            .is_ok_and(|v| (1..=1_000_000_000).contains(&v));
    if !cash_ok {
        return Err(invalid("practice_cash"));
    }
    let key = match change.api_key.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(k)
            if k.len() <= KEY_MAX && k.len() >= 8 && k.bytes().all(|b| b.is_ascii_graphic()) =>
        {
            Some(k.to_owned())
        }
        Some(_) => return Err(invalid("api_key")),
    };
    let before: Option<(String, bool, bool)> = sqlx::query_as(
        "SELECT kind, enabled, key_sealed IS NOT NULL FROM market_sources WHERE market = $1 FOR UPDATE",
    )
    .bind(market)
    .fetch_optional(&mut **tx)
    .await?;
    let (kind, was_enabled, had_key) = before.ok_or(AdminError::NotFound)?;
    if kind == "finnhub" && change.enabled && !had_key && key.is_none() {
        return Err(AdminError::Validation {
            field: "api_key",
            code: "required",
        });
    }
    let sealed = match &key {
        Some(k) => Some(
            secrets
                .seal(k.as_bytes(), &key_context(market))
                .map_err(|_| invalid("api_key"))?,
        ),
        None => None,
    };
    sqlx::query(
        "UPDATE market_sources SET enabled = $2, practice_cash = $3::numeric,
                key_sealed = COALESCE($4, key_sealed), updated_at = now(), updated_by = $5
          WHERE market = $1",
    )
    .bind(market)
    .bind(change.enabled)
    .bind(cash)
    .bind(sealed)
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "market_source.updated",
        ("market_source", market),
        json!({
            "enabled": { "from": was_enabled, "to": change.enabled },
            "practice_cash": cash,
            "key_replaced": key.is_some(),
        }),
        meta,
    )
    .await?;
    Ok(())
}

async fn load(
    conn: &mut PgConnection,
    secrets: &SecretBox,
    market: &str,
    only_enabled: bool,
) -> Result<Option<MarketSource>, AdminError> {
    let row: Option<(String, Option<Vec<u8>>)> = sqlx::query_as(
        "SELECT kind, key_sealed FROM market_sources WHERE market = $1 AND (enabled OR NOT $2)",
    )
    .bind(market)
    .bind(only_enabled)
    .fetch_optional(conn)
    .await?;
    let Some((kind, sealed)) = row else {
        return Ok(None);
    };
    let api_key = match sealed {
        Some(s) => Some(
            secrets
                .open(&s, &key_context(market))
                .ok()
                .and_then(|k| String::from_utf8(k).ok())
                .ok_or(AdminError::Conflict("key_unreadable"))?,
        ),
        None => None,
    };
    Ok(Some(MarketSource {
        market: market.to_owned(),
        kind,
        api_key,
    }))
}

/// A switched-on market's source, with its key opened. No staff check: the
/// key never leaves the server.
///
/// # Errors
/// `Conflict` (`key_unreadable`); database errors.
pub async fn source(
    conn: &mut PgConnection,
    secrets: &SecretBox,
    market: &str,
) -> Result<Option<MarketSource>, AdminError> {
    load(conn, secrets, market, true).await
}

/// Any market's source, switched off too, for staff to test it.
///
/// # Errors
/// `Forbidden` without `admin.modules.manage`; `NotFound`; `Conflict`
/// (`key_unreadable`); database errors.
pub async fn source_for_test(
    conn: &mut PgConnection,
    access: &PlatformAccess,
    secrets: &SecretBox,
    market: &str,
) -> Result<MarketSource, AdminError> {
    access.require(AdminPermission::ModulesManage)?;
    load(conn, secrets, market, false)
        .await?
        .ok_or(AdminError::NotFound)
}
