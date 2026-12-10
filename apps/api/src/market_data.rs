//! Prices for markets: kept in `market_quotes` for a minute, fetched from the
//! market's switched-on source when stale. Used by the API and the worker's
//! price alerts.

use markets::{Endpoints, MarketError};
use sqlx::PgPool;
use tenancy::markets::QuoteView;

/// What fetching needs.
#[derive(Clone, Copy)]
pub struct MarketEnv<'a> {
    pub pool: &'a PgPool,
    pub admin_pool: &'a PgPool,
    pub secrets: &'a infrastructure::crypto::SecretBox,
    pub http: &'a ai::HttpClient,
    pub endpoints: &'a Endpoints,
}

/// Why prices couldn't be fetched.
#[derive(Debug, PartialEq, Eq)]
pub enum FetchError {
    /// The market is switched off (or has no key).
    NotSetUp,
    Source(MarketError),
    Database,
}

impl FetchError {
    /// A short, stable code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::NotSetUp => "market_not_set_up",
            Self::Source(e) => e.code(),
            Self::Database => "database",
        }
    }
}

/// Most symbols fetched one by one (Finnhub) in one go.
const PER_SYMBOL_MAX: usize = 20;

/// Fetches prices for those of `symbols` not fetched in the last minute.
///
/// # Errors
/// See [`FetchError`].
pub async fn refresh(
    env: MarketEnv<'_>,
    market: &str,
    symbols: &[String],
) -> Result<(), FetchError> {
    let db = |e: sqlx::Error| {
        tracing::warn!(error = %e, "market prices: database error");
        FetchError::Database
    };
    let mut conn = env.pool.acquire().await.map_err(db)?;
    let stale = tenancy::markets::stale_symbols(&mut conn, market, symbols)
        .await
        .map_err(db)?;
    if stale.is_empty() {
        return Ok(());
    }
    let source = {
        let mut admin = env.admin_pool.acquire().await.map_err(db)?;
        admin::markets::source(&mut admin, env.secrets, market)
            .await
            .map_err(|_| FetchError::NotSetUp)?
            .ok_or(FetchError::NotSetUp)?
    };
    let quotes = fetch(env, &source, &stale).await?;
    tenancy::markets::store_quotes(&mut conn, market, &quotes)
        .await
        .map_err(db)
}

/// Fetches prices from a source: the DSE site prices every code at once;
/// Finnhub one symbol at a time.
///
/// # Errors
/// See [`FetchError`].
pub async fn fetch(
    env: MarketEnv<'_>,
    source: &admin::markets::MarketSource,
    symbols: &[String],
) -> Result<Vec<markets::Quote>, FetchError> {
    match source.kind.as_str() {
        "dse_site" => markets::dse_quotes(env.http, env.endpoints)
            .await
            .map_err(FetchError::Source),
        "finnhub" => {
            let key = source.api_key.as_deref().ok_or(FetchError::NotSetUp)?;
            let mut out = Vec::new();
            for symbol in symbols.iter().take(PER_SYMBOL_MAX) {
                match markets::finnhub_quote(env.http, env.endpoints, key, symbol).await {
                    Ok(Some(q)) => out.push(q),
                    Ok(None) => {}
                    Err(e) if out.is_empty() => return Err(FetchError::Source(e)),
                    Err(e) => {
                        tracing::warn!(error = %e, "Finnhub quote failed");
                        break;
                    }
                }
            }
            Ok(out)
        }
        _ => Err(FetchError::NotSetUp),
    }
}

/// Prices for `symbols`, fetched when stale. A source failure still returns
/// whatever was stored before, and the error.
///
/// # Errors
/// Database errors only; a source failure is the second value.
pub async fn priced(
    env: MarketEnv<'_>,
    market: &str,
    symbols: &[String],
) -> Result<(Vec<QuoteView>, Option<FetchError>), FetchError> {
    let failure = refresh(env, market, symbols).await.err();
    if failure == Some(FetchError::Database) {
        return Err(FetchError::Database);
    }
    let mut conn = env.pool.acquire().await.map_err(|_| FetchError::Database)?;
    let quotes = tenancy::markets::stored_quotes(&mut conn, market, symbols)
        .await
        .map_err(|_| FetchError::Database)?;
    Ok((quotes, failure))
}

/// Checks the price alerts: prices every symbol with an active alert and
/// fires those crossed. Returns how many fired.
///
/// # Errors
/// Database errors.
pub async fn alerts_pass(env: MarketEnv<'_>) -> Result<i32, sqlx::Error> {
    let symbols = tenancy::markets::alert_symbols(env.pool).await?;
    let mut fired = 0;
    let mut markets: Vec<&str> = symbols.iter().map(|(m, _)| m.as_str()).collect();
    markets.dedup();
    for market in markets {
        let wanted: Vec<String> = symbols
            .iter()
            .filter(|(m, _)| m == market)
            .map(|(_, s)| s.clone())
            .collect();
        let quotes = match priced(env, market, &wanted).await {
            Ok((q, None)) => q,
            Ok((q, Some(e))) => {
                tracing::warn!(market, error = e.code(), "price alert prices partly stale");
                q
            }
            Err(e) => {
                tracing::warn!(market, error = e.code(), "price alert check failed");
                continue;
            }
        };
        for q in quotes {
            // Only prices from the last few minutes count.
            if (time::OffsetDateTime::now_utc() - q.fetched_at).whole_minutes() <= 10 {
                fired +=
                    tenancy::markets::fire_alerts(env.pool, market, &q.symbol, &q.price).await?;
            }
        }
    }
    Ok(fired)
}
