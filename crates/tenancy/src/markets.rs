//! Markets: an organization's watchlists, price alerts and practice
//! trading with play money (never real orders). Needs the `markets` module;
//! any member may use it. Prices come from the caller (the API fetches them
//! from the market's data source and keeps them in `market_quotes`).

use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool, Postgres, Row as _, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::context;
use crate::error::TenancyError;
use crate::modules::{Localized, keys, require_module};
use crate::tenants::require_member;

/// Most symbols on one market's watchlist.
pub const WATCHLIST_MAX: i64 = 50;
/// Most active alerts an organization may have.
pub const ALERTS_MAX: i64 = 50;
/// How long a stored price counts as current, in seconds.
pub const QUOTE_FRESH_SECONDS: i64 = 60;

/// A market the organization can use.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct MarketView {
    /// `dse`, `us`, …
    pub market: String,
    #[schema(value_type = Object)]
    pub name: Localized,
    pub currency: String,
    /// Play money a practice account starts with.
    pub practice_cash: String,
}

/// A stored price.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct QuoteView {
    pub symbol: String,
    pub price: String,
    pub change_pct: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub fetched_at: OffsetDateTime,
}

/// A watched symbol with its last price.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct WatchItem {
    pub symbol: String,
    pub quote: Option<QuoteView>,
}

/// A price alert.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct AlertView {
    pub id: Uuid,
    pub symbol: String,
    /// `above` or `below`.
    pub direction: String,
    pub target: String,
    /// `active` or `fired`.
    pub status: String,
    pub created_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339::option")]
    pub fired_at: Option<OffsetDateTime>,
    pub fired_price: Option<String>,
}

/// A new alert.
#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct AlertInput {
    pub symbol: String,
    /// `above` or `below`.
    pub direction: String,
    /// The price, as decimal text.
    pub target: String,
}

/// Shares held in a practice account.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct Holding {
    pub symbol: String,
    pub quantity: i64,
    /// Average price paid.
    pub average_price: String,
}

/// A practice trade.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct TradeView {
    pub id: Uuid,
    pub symbol: String,
    /// `buy` or `sell`.
    pub side: String,
    pub quantity: i32,
    pub price: String,
    pub user_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// A practice account: play money, shares and trades since it started.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct PracticeView {
    pub market: String,
    pub currency: String,
    pub cash_start: String,
    pub cash: String,
    pub holdings: Vec<Holding>,
    /// Newest first, at most 100.
    pub trades: Vec<TradeView>,
    #[serde(with = "time::serde::rfc3339")]
    pub started_at: OffsetDateTime,
}

/// A practice trade to make at the current price.
#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct TradeInput {
    pub symbol: String,
    /// `buy` or `sell`.
    pub side: String,
    pub quantity: i32,
}

/// Checks a symbol's form.
///
/// # Errors
/// `symbol`: `invalid`.
pub fn check_symbol(raw: &str) -> Result<String, TenancyError> {
    markets::check_symbol(raw).ok_or_else(|| TenancyError::field("symbol", "invalid"))
}

/// A positive price with at most 4 decimals, as text.
fn check_price(field: &'static str, raw: &str) -> Result<String, TenancyError> {
    let v = raw.trim();
    let (int, frac) = v.split_once('.').unwrap_or((v, ""));
    let ok = !int.is_empty()
        && int.len() <= 12
        && frac.len() <= 4
        && int.bytes().all(|b| b.is_ascii_digit())
        && frac.bytes().all(|b| b.is_ascii_digit())
        && v.bytes().any(|b| (b'1'..=b'9').contains(&b));
    if ok {
        Ok(v.to_owned())
    } else {
        Err(TenancyError::field(field, "invalid"))
    }
}

/// Opens the organization for markets work: a member, the module, and a
/// switched-on market. Returns the market's currency.
async fn open(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    market: &str,
) -> Result<(Transaction<'static, Postgres>, String), TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    require_member(&mut tx, tenant_id, actor).await?;
    require_module(&mut tx, tenant_id, keys::MARKETS).await?;
    let currency: Option<String> =
        sqlx::query_scalar("SELECT currency FROM market_sources WHERE market = $1 AND enabled")
            .bind(market)
            .fetch_optional(&mut *tx)
            .await?;
    let currency = currency.ok_or(TenancyError::NotFound)?;
    Ok((tx, currency))
}

/// Refuses unless the caller may use `market` in this organization.
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn check(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    market: &str,
) -> Result<(), TenancyError> {
    let (tx, _) = open(pool, actor, tenant_id, market).await?;
    tx.commit().await?;
    Ok(())
}

/// The markets the organization can use, in order.
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn list_markets(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<Vec<MarketView>, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    require_member(&mut tx, tenant_id, actor).await?;
    require_module(&mut tx, tenant_id, keys::MARKETS).await?;
    let rows: Vec<(String, Json<Localized>, String, String)> = sqlx::query_as(
        "SELECT market, name, currency, trim_scale(practice_cash)::text FROM market_sources
          WHERE enabled ORDER BY sort_order, market",
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(rows
        .into_iter()
        .map(|(market, name, currency, practice_cash)| MarketView {
            market,
            name: name.0,
            currency,
            practice_cash,
        })
        .collect())
}

/// Stored prices for `symbols` (any age).
///
/// # Errors
/// Database errors.
pub async fn stored_quotes(
    conn: &mut PgConnection,
    market: &str,
    symbols: &[String],
) -> Result<Vec<QuoteView>, sqlx::Error> {
    let rows = sqlx::query(
        "SELECT symbol, trim_scale(price)::text, trim_scale(change_pct)::text, fetched_at
           FROM market_quotes WHERE market = $1 AND symbol = ANY($2)",
    )
    .bind(market)
    .bind(symbols)
    .fetch_all(conn)
    .await?;
    rows.iter()
        .map(|r| {
            Ok(QuoteView {
                symbol: r.try_get(0)?,
                price: r.try_get(1)?,
                change_pct: r.try_get(2)?,
                fetched_at: r.try_get(3)?,
            })
        })
        .collect()
}

/// Of `symbols`, those with no current stored price.
///
/// # Errors
/// Database errors.
pub async fn stale_symbols(
    conn: &mut PgConnection,
    market: &str,
    symbols: &[String],
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT s FROM unnest($2::text[]) AS s
          WHERE NOT EXISTS (SELECT 1 FROM market_quotes q
                             WHERE q.market = $1 AND q.symbol = s
                               AND q.fetched_at > now() - make_interval(secs => $3))",
    )
    .bind(market)
    .bind(symbols)
    .bind(QUOTE_FRESH_SECONDS as f64)
    .fetch_all(conn)
    .await
}

/// Keeps fresh prices.
///
/// # Errors
/// Database errors.
pub async fn store_quotes(
    conn: &mut PgConnection,
    market: &str,
    quotes: &[markets::Quote],
) -> Result<(), sqlx::Error> {
    if quotes.is_empty() {
        return Ok(());
    }
    let symbols: Vec<&str> = quotes.iter().map(|q| q.symbol.as_str()).collect();
    let prices: Vec<&str> = quotes.iter().map(|q| q.price.as_str()).collect();
    let changes: Vec<Option<&str>> = quotes.iter().map(|q| q.change_pct.as_deref()).collect();
    sqlx::query(
        "INSERT INTO market_quotes (market, symbol, price, change_pct, fetched_at)
         SELECT $1, s, p::numeric, c::numeric, now()
           FROM unnest($2::text[], $3::text[], $4::text[]) AS t (s, p, c)
         ON CONFLICT (market, symbol) DO UPDATE
            SET price = EXCLUDED.price, change_pct = EXCLUDED.change_pct, fetched_at = now()",
    )
    .bind(market)
    .bind(&symbols)
    .bind(&prices)
    .bind(&changes)
    .execute(conn)
    .await?;
    Ok(())
}

/// The watchlist's symbols, in the order added.
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn watchlist_symbols(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    market: &str,
) -> Result<Vec<String>, TenancyError> {
    let (mut tx, _) = open(pool, actor, tenant_id, market).await?;
    let symbols = sqlx::query_scalar(
        "SELECT symbol FROM market_watchlist WHERE tenant_id = $1 AND market = $2
          ORDER BY created_at, symbol",
    )
    .bind(tenant_id)
    .bind(market)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(symbols)
}

/// Adds a symbol the caller has priced (so it exists) to the watchlist.
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; `Conflict` (`watchlist_full`); database errors.
pub async fn watch(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    market: &str,
    symbol: &str,
) -> Result<(), TenancyError> {
    let (mut tx, _) = open(pool, actor, tenant_id, market).await?;
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM market_watchlist WHERE tenant_id = $1 AND market = $2",
    )
    .bind(tenant_id)
    .bind(market)
    .fetch_one(&mut *tx)
    .await?;
    if count >= WATCHLIST_MAX {
        return Err(TenancyError::Conflict("watchlist_full"));
    }
    sqlx::query(
        "INSERT INTO market_watchlist (id, tenant_id, market, symbol, added_by)
         VALUES ($1, $2, $3, $4, $5) ON CONFLICT (tenant_id, market, symbol) DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(tenant_id)
    .bind(market)
    .bind(symbol)
    .bind(actor)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Takes a symbol off the watchlist.
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn unwatch(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    market: &str,
    symbol: &str,
) -> Result<(), TenancyError> {
    let (mut tx, _) = open(pool, actor, tenant_id, market).await?;
    let gone = sqlx::query(
        "DELETE FROM market_watchlist WHERE tenant_id = $1 AND market = $2 AND symbol = $3",
    )
    .bind(tenant_id)
    .bind(market)
    .bind(symbol)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    tx.commit().await?;
    if gone == 0 {
        return Err(TenancyError::NotFound);
    }
    Ok(())
}

fn alert_view(r: &sqlx::postgres::PgRow) -> Result<AlertView, sqlx::Error> {
    Ok(AlertView {
        id: r.try_get(0)?,
        symbol: r.try_get(1)?,
        direction: r.try_get(2)?,
        target: r.try_get(3)?,
        status: r.try_get(4)?,
        created_by_name: r.try_get(5)?,
        created_at: r.try_get(6)?,
        fired_at: r.try_get(7)?,
        fired_price: r.try_get(8)?,
    })
}

const ALERT_SELECT: &str =
    "SELECT a.id, a.symbol, a.direction, trim_scale(a.target)::text, a.status,
        u.display_name, a.created_at, a.fired_at, trim_scale(a.fired_price)::text
   FROM price_alerts a LEFT JOIN users u ON u.id = a.created_by
  WHERE a.tenant_id = $1 AND a.market = $2";

/// The market's alerts: active first, then the latest fired (100 in all).
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn alerts(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    market: &str,
) -> Result<Vec<AlertView>, TenancyError> {
    let (mut tx, _) = open(pool, actor, tenant_id, market).await?;
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{ALERT_SELECT} ORDER BY (a.status = 'active') DESC, coalesce(a.fired_at, a.created_at) DESC LIMIT 100"
    )))
    .bind(tenant_id)
    .bind(market)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(rows.iter().map(alert_view).collect::<Result<_, _>>()?)
}

/// Sets an alert on a symbol the caller has priced.
///
/// # Errors
/// Validation (`direction`, `target`); `NotFound`; `ModuleNotEnabled`;
/// `Conflict` (`alerts_full`); database errors.
pub async fn add_alert(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    market: &str,
    symbol: &str,
    input: &AlertInput,
) -> Result<AlertView, TenancyError> {
    if !matches!(input.direction.as_str(), "above" | "below") {
        return Err(TenancyError::field("direction", "invalid"));
    }
    let target = check_price("target", &input.target)?;
    let (mut tx, _) = open(pool, actor, tenant_id, market).await?;
    let active: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM price_alerts WHERE tenant_id = $1 AND status = 'active'",
    )
    .bind(tenant_id)
    .fetch_one(&mut *tx)
    .await?;
    if active >= ALERTS_MAX {
        return Err(TenancyError::Conflict("alerts_full"));
    }
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO price_alerts (id, tenant_id, market, symbol, direction, target, created_by)
         VALUES ($1, $2, $3, $4, $5, $6::numeric, $7)",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(market)
    .bind(symbol)
    .bind(&input.direction)
    .bind(&target)
    .bind(actor)
    .execute(&mut *tx)
    .await?;
    let row = sqlx::query(sqlx::AssertSqlSafe(format!("{ALERT_SELECT} AND a.id = $3")))
        .bind(tenant_id)
        .bind(market)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(alert_view(&row)?)
}

/// Removes an alert.
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn delete_alert(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    market: &str,
    id: Uuid,
) -> Result<(), TenancyError> {
    let (mut tx, _) = open(pool, actor, tenant_id, market).await?;
    let gone =
        sqlx::query("DELETE FROM price_alerts WHERE tenant_id = $1 AND market = $2 AND id = $3")
            .bind(tenant_id)
            .bind(market)
            .bind(id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
    tx.commit().await?;
    if gone == 0 {
        return Err(TenancyError::NotFound);
    }
    Ok(())
}

/// The account row, made on first use with the market's play money.
async fn account(
    tx: &mut Transaction<'static, Postgres>,
    tenant_id: Uuid,
    market: &str,
) -> Result<(OffsetDateTime, String), TenancyError> {
    sqlx::query(
        "INSERT INTO practice_accounts (tenant_id, market, cash_start)
         SELECT $1, market, practice_cash FROM market_sources WHERE market = $2
         ON CONFLICT (tenant_id, market) DO NOTHING",
    )
    .bind(tenant_id)
    .bind(market)
    .execute(&mut **tx)
    .await?;
    Ok(sqlx::query_as(
        "SELECT started_at, trim_scale(cash_start)::text FROM practice_accounts
          WHERE tenant_id = $1 AND market = $2 FOR UPDATE",
    )
    .bind(tenant_id)
    .bind(market)
    .fetch_one(&mut **tx)
    .await?)
}

async fn practice_view(
    tx: &mut Transaction<'static, Postgres>,
    tenant_id: Uuid,
    market: &str,
    currency: String,
) -> Result<PracticeView, TenancyError> {
    let (started_at, cash_start) = account(tx, tenant_id, market).await?;
    let cash: String = sqlx::query_scalar(
        "SELECT trim_scale(a.cash_start - coalesce(sum(CASE t.side WHEN 'buy' THEN t.quantity * t.price
                                                         ELSE -t.quantity * t.price END), 0))::text
           FROM practice_accounts a
           LEFT JOIN practice_trades t ON t.tenant_id = a.tenant_id AND t.market = a.market
                                       AND t.created_at >= a.started_at
          WHERE a.tenant_id = $1 AND a.market = $2
          GROUP BY a.cash_start",
    )
    .bind(tenant_id)
    .bind(market)
    .fetch_one(&mut **tx)
    .await?;
    let holdings: Vec<(String, i64, String)> = sqlx::query_as(
        "SELECT t.symbol,
                sum(CASE t.side WHEN 'buy' THEN t.quantity ELSE -t.quantity END)::bigint,
                trim_scale(round(sum(t.quantity * t.price) FILTER (WHERE t.side = 'buy')
                      / nullif(sum(t.quantity) FILTER (WHERE t.side = 'buy'), 0), 4))::text
           FROM practice_trades t
           JOIN practice_accounts a ON a.tenant_id = t.tenant_id AND a.market = t.market
          WHERE t.tenant_id = $1 AND t.market = $2 AND t.created_at >= a.started_at
          GROUP BY t.symbol
         HAVING sum(CASE t.side WHEN 'buy' THEN t.quantity ELSE -t.quantity END) > 0
          ORDER BY t.symbol",
    )
    .bind(tenant_id)
    .bind(market)
    .fetch_all(&mut **tx)
    .await?;
    let trades = sqlx::query(
        "SELECT t.id, t.symbol, t.side, t.quantity, trim_scale(t.price)::text, u.display_name, t.created_at
           FROM practice_trades t
           JOIN practice_accounts a ON a.tenant_id = t.tenant_id AND a.market = t.market
           LEFT JOIN users u ON u.id = t.user_id
          WHERE t.tenant_id = $1 AND t.market = $2 AND t.created_at >= a.started_at
          ORDER BY t.created_at DESC, t.id DESC LIMIT 100",
    )
    .bind(tenant_id)
    .bind(market)
    .fetch_all(&mut **tx)
    .await?
    .iter()
    .map(|r| {
        Ok(TradeView {
            id: r.try_get(0)?,
            symbol: r.try_get(1)?,
            side: r.try_get(2)?,
            quantity: r.try_get(3)?,
            price: r.try_get(4)?,
            user_name: r.try_get(5)?,
            created_at: r.try_get(6)?,
        })
    })
    .collect::<Result<Vec<_>, sqlx::Error>>()?;
    Ok(PracticeView {
        market: market.to_owned(),
        currency,
        cash_start,
        cash,
        holdings: holdings
            .into_iter()
            .map(|(symbol, quantity, average_price)| Holding {
                symbol,
                quantity,
                average_price,
            })
            .collect(),
        trades,
        started_at,
    })
}

/// The practice account (made with the market's play money on first use).
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn practice(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    market: &str,
) -> Result<PracticeView, TenancyError> {
    let (mut tx, currency) = open(pool, actor, tenant_id, market).await?;
    let view = practice_view(&mut tx, tenant_id, market, currency).await?;
    tx.commit().await?;
    Ok(view)
}

/// Checks a trade's side and quantity.
///
/// # Errors
/// `side` or `quantity`: `invalid`.
pub fn check_trade(input: &TradeInput) -> Result<(), TenancyError> {
    if !matches!(input.side.as_str(), "buy" | "sell") {
        return Err(TenancyError::field("side", "invalid"));
    }
    if !(1..=10_000_000).contains(&input.quantity) {
        return Err(TenancyError::field("quantity", "invalid"));
    }
    Ok(())
}

/// Makes a practice trade at `price` (the current price, which the caller
/// fetched). Buying needs the play money; selling needs the shares.
///
/// # Errors
/// Validation; `Conflict` (`not_enough_cash`, `not_enough_shares`);
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn trade(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    market: &str,
    symbol: &str,
    input: &TradeInput,
    price: &str,
) -> Result<PracticeView, TenancyError> {
    check_trade(input)?;
    let (mut tx, currency) = open(pool, actor, tenant_id, market).await?;
    // Locks the account, so trades of one organization go one at a time.
    let before = practice_view(&mut tx, tenant_id, market, currency.clone()).await?;
    let ok: bool = if input.side == "buy" {
        sqlx::query_scalar("SELECT $1::numeric * $2::numeric <= $3::numeric")
            .bind(i64::from(input.quantity))
            .bind(price)
            .bind(&before.cash)
            .fetch_one(&mut *tx)
            .await?
    } else {
        before
            .holdings
            .iter()
            .any(|h| h.symbol == symbol && h.quantity >= i64::from(input.quantity))
    };
    if !ok {
        return Err(TenancyError::Conflict(if input.side == "buy" {
            "not_enough_cash"
        } else {
            "not_enough_shares"
        }));
    }
    sqlx::query(
        "INSERT INTO practice_trades (id, tenant_id, market, symbol, side, quantity, price, user_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7::numeric, $8)",
    )
    .bind(Uuid::now_v7())
    .bind(tenant_id)
    .bind(market)
    .bind(symbol)
    .bind(&input.side)
    .bind(input.quantity)
    .bind(price)
    .bind(actor)
    .execute(&mut *tx)
    .await?;
    let view = practice_view(&mut tx, tenant_id, market, currency).await?;
    tx.commit().await?;
    Ok(view)
}

/// Starts the practice account again with the market's play money. Old
/// trades are kept but no longer count.
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn reset(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    market: &str,
) -> Result<PracticeView, TenancyError> {
    let (mut tx, currency) = open(pool, actor, tenant_id, market).await?;
    account(&mut tx, tenant_id, market).await?;
    sqlx::query(
        "UPDATE practice_accounts a
            SET started_at = clock_timestamp(), cash_start = s.practice_cash
           FROM market_sources s
          WHERE a.tenant_id = $1 AND a.market = $2 AND s.market = a.market",
    )
    .bind(tenant_id)
    .bind(market)
    .execute(&mut *tx)
    .await?;
    let view = practice_view(&mut tx, tenant_id, market, currency).await?;
    tx.commit().await?;
    Ok(view)
}

/// Symbols with active alerts, for the worker.
///
/// # Errors
/// Database errors.
pub async fn alert_symbols(pool: &PgPool) -> Result<Vec<(String, String)>, sqlx::Error> {
    sqlx::query_as("SELECT market, symbol FROM market_alert_symbols()")
        .fetch_all(pool)
        .await
}

/// Fires the alerts `price` crosses; returns how many.
///
/// # Errors
/// Database errors.
pub async fn fire_alerts(
    pool: &PgPool,
    market: &str,
    symbol: &str,
    price: &str,
) -> Result<i32, sqlx::Error> {
    sqlx::query_scalar("SELECT fire_price_alerts($1, $2, $3::numeric)")
        .bind(market)
        .bind(symbol)
        .bind(price)
        .fetch_one(pool)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_prices_and_trades() {
        assert!(check_price("t", "240").is_ok());
        assert!(check_price("t", "0.5").is_ok());
        for bad in ["", "0", "0.0000", "-1", "1.23456", "1e3", "abc", ".5"] {
            assert!(check_price("t", bad).is_err(), "{bad}");
        }
        let t = |side: &str, quantity| TradeInput {
            symbol: "GP".to_owned(),
            side: side.to_owned(),
            quantity,
        };
        assert!(check_trade(&t("buy", 10)).is_ok());
        assert!(check_trade(&t("short", 10)).is_err());
        assert!(check_trade(&t("sell", 0)).is_err());
    }
}
