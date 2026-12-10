//! Markets: watchlists, prices, price alerts and practice trading with play
//! money (never real orders), for organizations with the `markets` module;
//! and (staff) each market's data source.

use std::time::Duration;

use admin::markets::{MarketSourceUpdate, MarketSourceView};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse as _, Response};
use platform_core::ErrorCode;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tenancy::error::TenancyError;
use tenancy::markets::{
    self, AlertInput, AlertView, MarketView, PracticeView, QuoteView, TradeInput, WatchItem,
};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::auth::{AuthState, ClientMeta, Limit, RequireSession, auth_state, enforce};
use crate::error::ApiError;
use crate::market_data::{self, FetchError, MarketEnv};
use crate::routes::admin::{DENIED, Staff, db_error, request_meta};
use crate::routes::admin_settings::{admin_conn, admin_tx};
use crate::state::AppState;

/// A symbol to watch.
#[derive(Debug, Deserialize, ToSchema)]
pub struct WatchInput {
    pub symbol: String,
}

/// A symbol's price, with recent news where the source has it.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SymbolView {
    pub quote: QuoteView,
    /// Headlines from the last week (US stocks); empty otherwise.
    #[schema(value_type = Vec<Object>)]
    pub news: Vec<serde_json::Value>,
}

/// The result of a staff test of a market's source.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct SourceTestResult {
    pub ok: bool,
    /// How many prices came back.
    pub prices: usize,
    /// One of them, e.g. `GP 232.1`.
    pub sample: Option<String>,
    pub error: Option<String>,
}

/// A staff test: which symbol to price (US); the DSE prices them all.
#[derive(Debug, Default, Deserialize, ToSchema)]
pub struct SourceTestInput {
    #[serde(default)]
    pub symbol: Option<String>,
}

fn env(auth: &AuthState) -> MarketEnv<'_> {
    MarketEnv {
        pool: &auth.pool,
        admin_pool: &auth.admin_pool,
        secrets: &auth.secrets,
        http: &auth.ai_http,
        endpoints: &auth.markets,
    }
}

fn fetch_error(e: &FetchError) -> ApiError {
    match e {
        FetchError::NotSetUp => TenancyError::Conflict("market_not_set_up").into(),
        FetchError::Database => ApiError::new(ErrorCode::ServiceUnavailable),
        FetchError::Source(s) => {
            ApiError::new(ErrorCode::ServiceUnavailable).with_details(json!({ "reason": s.code() }))
        }
    }
}

async fn reads(auth: &AuthState, actor: Uuid) -> Result<(), ApiError> {
    enforce(
        auth,
        &[Limit {
            key: format!("markets:{actor}"),
            max: 300,
            window: Duration::from_secs(10 * 60),
        }],
    )
    .await
}

/// One symbol's current price; `symbol` `unknown` when the source has none.
async fn price_of(auth: &AuthState, market: &str, symbol: &str) -> Result<QuoteView, ApiError> {
    let (quotes, failure) = market_data::priced(env(auth), market, &[symbol.to_owned()])
        .await
        .map_err(|e| fetch_error(&e))?;
    match (quotes.into_iter().next(), failure) {
        (Some(q), None) => Ok(q),
        // A failed fetch must not trade at an old price.
        (_, Some(e)) => Err(fetch_error(&e)),
        (None, None) => Err(TenancyError::field("symbol", "unknown").into()),
    }
}

/// The markets the organization can use. Any member; needs the `markets` module.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/markets", tag = "markets",
    params(("tenant_id" = Uuid, Path)),
    responses((status = 200, body = [MarketView]), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn list_markets(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path(tenant_id): Path<Uuid>,
) -> Result<Json<Vec<MarketView>>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        markets::list_markets(&auth.pool, s.user.id, tenant_id).await?,
    ))
}

/// The watchlist with current prices (a minute old at most, when the source
/// answers). Any member.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/markets/{market}/watchlist", tag = "markets",
    params(("tenant_id" = Uuid, Path), ("market" = String, Path)),
    responses((status = 200, body = [WatchItem]), (status = 403, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn watchlist(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, market)): Path<(Uuid, String)>,
) -> Result<Json<Vec<WatchItem>>, ApiError> {
    let auth = auth_state(&state)?;
    reads(auth, s.user.id).await?;
    let symbols = markets::watchlist_symbols(&auth.pool, s.user.id, tenant_id, &market).await?;
    let (quotes, failure) = market_data::priced(env(auth), &market, &symbols)
        .await
        .map_err(|e| fetch_error(&e))?;
    if let Some(e) = failure {
        tracing::warn!(market, error = e.code(), "watchlist prices may be old");
    }
    Ok(Json(
        symbols
            .into_iter()
            .map(|symbol| WatchItem {
                quote: quotes.iter().find(|q| q.symbol == symbol).cloned(),
                symbol,
            })
            .collect(),
    ))
}

/// Watch a symbol; it must have a price at the market's source. Any member.
/// At most 50 per market.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/markets/{market}/watchlist", tag = "markets",
    params(("tenant_id" = Uuid, Path), ("market" = String, Path)), request_body = WatchInput,
    responses((status = 201, body = WatchItem), (status = 404, body = platform_core::ErrorEnvelope),
              (status = 409, description = "`watchlist_full` or `market_not_set_up`", body = platform_core::ErrorEnvelope),
              (status = 422, description = "`symbol`: `invalid` or `unknown`", body = platform_core::ErrorEnvelope),
              (status = 503, description = "The source failed; `reason` says how", body = platform_core::ErrorEnvelope)))]
pub async fn watch(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, market)): Path<(Uuid, String)>,
    Json(body): Json<WatchInput>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    reads(auth, s.user.id).await?;
    let symbol = markets::check_symbol(&body.symbol)?;
    markets::check(&auth.pool, s.user.id, tenant_id, &market).await?;
    let quote = price_of(auth, &market, &symbol).await?;
    markets::watch(&auth.pool, s.user.id, tenant_id, &market, &symbol).await?;
    Ok((
        StatusCode::CREATED,
        Json(WatchItem {
            symbol,
            quote: Some(quote),
        }),
    )
        .into_response())
}

/// Stop watching a symbol. Any member.
#[utoipa::path(delete, path = "/api/v1/tenants/{tenant_id}/markets/{market}/watchlist/{symbol}", tag = "markets",
    params(("tenant_id" = Uuid, Path), ("market" = String, Path), ("symbol" = String, Path)),
    responses((status = 204), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn unwatch(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, market, symbol)): Path<(Uuid, String, String)>,
) -> Result<StatusCode, ApiError> {
    let auth = auth_state(&state)?;
    let symbol = markets::check_symbol(&symbol).map_err(|_| TenancyError::NotFound)?;
    markets::unwatch(&auth.pool, s.user.id, tenant_id, &market, &symbol).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// A symbol's current price, and news headlines from the last week where
/// the source has them (US stocks). Any member.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/markets/{market}/symbols/{symbol}", tag = "markets",
    params(("tenant_id" = Uuid, Path), ("market" = String, Path), ("symbol" = String, Path)),
    responses((status = 200, body = SymbolView), (status = 404, body = platform_core::ErrorEnvelope),
              (status = 422, description = "`symbol`: `invalid` or `unknown`", body = platform_core::ErrorEnvelope),
              (status = 503, description = "The source failed", body = platform_core::ErrorEnvelope)))]
pub async fn symbol(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, market, symbol)): Path<(Uuid, String, String)>,
) -> Result<Json<SymbolView>, ApiError> {
    let auth = auth_state(&state)?;
    reads(auth, s.user.id).await?;
    let symbol = markets::check_symbol(&symbol)?;
    markets::check(&auth.pool, s.user.id, tenant_id, &market).await?;
    let quote = price_of(auth, &market, &symbol).await?;
    let source = {
        let mut conn = admin_conn(&state).await?;
        admin::markets::source(&mut conn, &auth.secrets, &market).await?
    };
    let news = match source {
        Some(src) if src.kind == "finnhub" => match src.api_key.as_deref() {
            Some(key) => markets_news(auth, key, &symbol).await,
            None => Vec::new(),
        },
        _ => Vec::new(),
    };
    Ok(Json(SymbolView { quote, news }))
}

async fn markets_news(auth: &AuthState, key: &str, symbol: &str) -> Vec<serde_json::Value> {
    match ::markets::finnhub_news(&auth.ai_http, &auth.markets, key, symbol, 8).await {
        Ok(items) => items
            .into_iter()
            .filter_map(|n| serde_json::to_value(n).ok())
            .collect(),
        Err(e) => {
            tracing::warn!(error = %e, "Finnhub news failed");
            Vec::new()
        }
    }
}

/// The market's price alerts: active first, then the latest fired. Any member.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/markets/{market}/alerts", tag = "markets",
    params(("tenant_id" = Uuid, Path), ("market" = String, Path)),
    responses((status = 200, body = [AlertView]), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn alerts(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, market)): Path<(Uuid, String)>,
) -> Result<Json<Vec<AlertView>>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        markets::alerts(&auth.pool, s.user.id, tenant_id, &market).await?,
    ))
}

/// Set a price alert: a notification (and an email if unread) when the
/// price reaches it, checked every 5 minutes. Any member; 50 active at most.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/markets/{market}/alerts", tag = "markets",
    params(("tenant_id" = Uuid, Path), ("market" = String, Path)), request_body = AlertInput,
    responses((status = 201, body = AlertView), (status = 404, body = platform_core::ErrorEnvelope),
              (status = 409, description = "`alerts_full` or `market_not_set_up`", body = platform_core::ErrorEnvelope),
              (status = 422, description = "`symbol`, `direction` or `target`", body = platform_core::ErrorEnvelope),
              (status = 503, description = "The source failed", body = platform_core::ErrorEnvelope)))]
pub async fn add_alert(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, market)): Path<(Uuid, String)>,
    Json(body): Json<AlertInput>,
) -> Result<Response, ApiError> {
    let auth = auth_state(&state)?;
    reads(auth, s.user.id).await?;
    let symbol = markets::check_symbol(&body.symbol)?;
    markets::check(&auth.pool, s.user.id, tenant_id, &market).await?;
    price_of(auth, &market, &symbol).await?;
    let view =
        markets::add_alert(&auth.pool, s.user.id, tenant_id, &market, &symbol, &body).await?;
    Ok((StatusCode::CREATED, Json(view)).into_response())
}

/// Remove a price alert. Any member.
#[utoipa::path(delete, path = "/api/v1/tenants/{tenant_id}/markets/{market}/alerts/{alert_id}", tag = "markets",
    params(("tenant_id" = Uuid, Path), ("market" = String, Path), ("alert_id" = Uuid, Path)),
    responses((status = 204), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn delete_alert(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, market, id)): Path<(Uuid, String, Uuid)>,
) -> Result<StatusCode, ApiError> {
    let auth = auth_state(&state)?;
    markets::delete_alert(&auth.pool, s.user.id, tenant_id, &market, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The practice account: play money, shares and trades. Any member.
#[utoipa::path(get, path = "/api/v1/tenants/{tenant_id}/markets/{market}/practice", tag = "markets",
    params(("tenant_id" = Uuid, Path), ("market" = String, Path)),
    responses((status = 200, body = PracticeView), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn practice(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, market)): Path<(Uuid, String)>,
) -> Result<Json<PracticeView>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        markets::practice(&auth.pool, s.user.id, tenant_id, &market).await?,
    ))
}

/// A practice trade at the current price, with play money. No real order is
/// ever placed. Any member; 60 every 10 minutes.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/markets/{market}/practice/trades", tag = "markets",
    params(("tenant_id" = Uuid, Path), ("market" = String, Path)), request_body = TradeInput,
    responses((status = 200, body = PracticeView), (status = 404, body = platform_core::ErrorEnvelope),
              (status = 409, description = "`not_enough_cash`, `not_enough_shares` or `market_not_set_up`", body = platform_core::ErrorEnvelope),
              (status = 422, description = "`symbol`, `side` or `quantity`", body = platform_core::ErrorEnvelope),
              (status = 429, body = platform_core::ErrorEnvelope),
              (status = 503, description = "The source failed", body = platform_core::ErrorEnvelope)))]
pub async fn trade(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, market)): Path<(Uuid, String)>,
    Json(body): Json<TradeInput>,
) -> Result<Json<PracticeView>, ApiError> {
    let auth = auth_state(&state)?;
    enforce(
        auth,
        &[Limit {
            key: format!("practice-trades:{}", s.user.id),
            max: 60,
            window: Duration::from_secs(10 * 60),
        }],
    )
    .await?;
    let symbol = markets::check_symbol(&body.symbol)?;
    markets::check_trade(&body)?;
    markets::check(&auth.pool, s.user.id, tenant_id, &market).await?;
    let quote = price_of(auth, &market, &symbol).await?;
    Ok(Json(
        markets::trade(
            &auth.pool,
            s.user.id,
            tenant_id,
            &market,
            &symbol,
            &body,
            &quote.price,
        )
        .await?,
    ))
}

/// Start the practice account again with the market's play money. Old
/// trades are kept but no longer count. Any member.
#[utoipa::path(post, path = "/api/v1/tenants/{tenant_id}/markets/{market}/practice/reset", tag = "markets",
    params(("tenant_id" = Uuid, Path), ("market" = String, Path)),
    responses((status = 200, body = PracticeView), (status = 404, body = platform_core::ErrorEnvelope)))]
pub async fn reset(
    State(state): State<AppState>,
    RequireSession(s): RequireSession,
    Path((tenant_id, market)): Path<(Uuid, String)>,
) -> Result<Json<PracticeView>, ApiError> {
    let auth = auth_state(&state)?;
    Ok(Json(
        markets::reset(&auth.pool, s.user.id, tenant_id, &market).await?,
    ))
}

// ---------- staff ----------

/// Every market's data source (never keys). Needs `admin.modules.read`.
#[utoipa::path(get, path = "/api/v1/admin/markets", tag = "admin",
    responses((status = 200, body = [MarketSourceView]), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope)))]
pub async fn admin_list(
    State(state): State<AppState>,
    staff: Staff,
) -> Result<Json<Vec<MarketSourceView>>, ApiError> {
    let mut conn = admin_conn(&state).await?;
    Ok(Json(admin::markets::list(&mut conn, &staff.access).await?))
}

/// Switch a market's source on or off, set its play money, or enter its key.
/// Needs `admin.modules.manage`.
#[utoipa::path(put, path = "/api/v1/admin/markets/{market}", tag = "admin",
    params(("market" = String, Path)), request_body = MarketSourceUpdate,
    responses((status = 204), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope),
              (status = 422, description = "`practice_cash` or `api_key`", body = platform_core::ErrorEnvelope)))]
pub async fn admin_update(
    State(state): State<AppState>,
    meta: ClientMeta,
    staff: Staff,
    Path(market): Path<String>,
    Json(body): Json<MarketSourceUpdate>,
) -> Result<StatusCode, ApiError> {
    let auth = auth_state(&state)?;
    let mut tx = admin_tx(&state).await?;
    admin::markets::update(
        &mut tx,
        &staff.access,
        &auth.secrets,
        &market,
        &body,
        &request_meta(&meta),
    )
    .await?;
    tx.commit().await.map_err(db_error)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Try a market's source (switched off too): fetch prices and show one.
/// Needs `admin.modules.manage`. At most 10 every 15 minutes.
#[utoipa::path(post, path = "/api/v1/admin/markets/{market}/test", tag = "admin",
    params(("market" = String, Path)), request_body = SourceTestInput,
    responses((status = 200, body = SourceTestResult), (status = 403, description = DENIED, body = platform_core::ErrorEnvelope),
              (status = 404, body = platform_core::ErrorEnvelope), (status = 429, body = platform_core::ErrorEnvelope)))]
pub async fn admin_test(
    State(state): State<AppState>,
    staff: Staff,
    Path(market): Path<String>,
    body: Option<Json<SourceTestInput>>,
) -> Result<Json<SourceTestResult>, ApiError> {
    let auth = auth_state(&state)?;
    staff
        .access
        .require(admin::AdminPermission::ModulesManage)?;
    enforce(
        auth,
        &[Limit {
            key: format!("market-test:{}", staff.session.user.id),
            max: 10,
            window: Duration::from_secs(15 * 60),
        }],
    )
    .await?;
    let source = {
        let mut conn = admin_conn(&state).await?;
        admin::markets::source_for_test(&mut conn, &staff.access, &auth.secrets, &market).await?
    };
    let symbol = body
        .and_then(|Json(b)| b.symbol)
        .and_then(|s| ::markets::check_symbol(&s))
        .unwrap_or_else(|| "AAPL".to_owned());
    Ok(Json(
        match market_data::fetch(env(auth), &source, &[symbol]).await {
            Ok(quotes) => SourceTestResult {
                ok: !quotes.is_empty(),
                prices: quotes.len(),
                sample: quotes.first().map(|q| format!("{} {}", q.symbol, q.price)),
                error: quotes.is_empty().then(|| "no_prices".to_owned()),
            },
            Err(e) => SourceTestResult {
                ok: false,
                prices: 0,
                sample: None,
                error: Some(e.code().to_owned()),
            },
        },
    ))
}
