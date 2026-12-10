//! Market data for research, alerts and practice trading (never orders).
//!
//! Two kinds of source, each switched on by staff per market:
//! - `dse_site`: the Dhaka Stock Exchange's public website, whose home page
//!   carries every listed code's latest price (one read prices them all);
//! - `finnhub`: US stocks through Finnhub's API, with a key staff enter:
//!   a quote per symbol and recent company news.
//!
//! Prices are returned as decimal text, ready for `numeric` columns.

use serde::Deserialize;

/// Where the sources live (tests point them at stand-ins).
#[derive(Clone, Debug)]
pub struct Endpoints {
    pub dse: String,
    pub finnhub: String,
}

impl Endpoints {
    /// The real sites.
    #[must_use]
    pub fn live() -> Self {
        Self {
            dse: "https://www.dse.com.bd".to_owned(),
            finnhub: "https://finnhub.io".to_owned(),
        }
    }
}

/// A source's latest price for one symbol.
#[derive(Clone, Debug, PartialEq)]
pub struct Quote {
    pub symbol: String,
    /// Decimal text, e.g. `232.1000`.
    pub price: String,
    /// Change since the previous close, in percent, as decimal text.
    pub change_pct: Option<String>,
}

/// A news headline about a company.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct NewsItem {
    pub headline: String,
    pub source: String,
    pub url: String,
    /// RFC 3339.
    pub published_at: String,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum MarketError {
    #[error("the market data source refused the key")]
    KeyRejected,
    #[error("the market data source is busy")]
    RateLimited,
    #[error("the market data source can't be reached")]
    Unavailable,
    #[error("unexpected answer from the market data source")]
    BadResponse,
}

impl MarketError {
    /// A short, stable code.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::KeyRejected => "key_rejected",
            Self::RateLimited => "rate_limited",
            Self::Unavailable => "unavailable",
            Self::BadResponse => "bad_response",
        }
    }
}

fn status_error(status: u16) -> MarketError {
    match status {
        401 | 403 => MarketError::KeyRejected,
        429 => MarketError::RateLimited,
        _ => MarketError::Unavailable,
    }
}

/// A symbol in the form markets use: letters and digits, with `.` or `-`
/// (US share classes, e.g. `BRK.B`), upper-cased. `None` if it isn't one.
#[must_use]
pub fn check_symbol(raw: &str) -> Option<String> {
    let s = raw.trim().to_ascii_uppercase();
    let ok = (1..=20).contains(&s.len())
        && s.bytes().next().is_some_and(|b| b.is_ascii_alphanumeric())
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'.' || b == b'-');
    ok.then_some(s)
}

fn decimal(v: f64) -> Option<String> {
    (v.is_finite() && v > 0.0).then(|| format!("{v:.4}"))
}

fn percent(v: f64) -> Option<String> {
    v.is_finite().then(|| format!("{v:.4}"))
}

#[derive(Deserialize)]
struct DseTick {
    code: String,
    price: serde_json::Value,
    #[serde(default)]
    change: Option<f64>,
}

/// Every price on the DSE home page. The page embeds its ticker as data
/// (`tickerInitial`), escaped inside the page's script payload.
#[must_use]
pub fn parse_dse_home(html: &str) -> Vec<Quote> {
    const MARK: &str = "tickerInitial";
    let Some(at) = html.find(MARK) else {
        return Vec::new();
    };
    let rest = &html[at + MARK.len()..];
    let Some(open) = rest.find('[') else {
        return Vec::new();
    };
    let Some(close) = rest[open..].find(']') else {
        return Vec::new();
    };
    let raw = rest[open..=open + close].replace("\\\"", "\"");
    let ticks: Vec<DseTick> = serde_json::from_str(&raw).unwrap_or_default();
    ticks
        .into_iter()
        .filter_map(|t| {
            let symbol = check_symbol(&t.code)?;
            let price = match &t.price {
                serde_json::Value::String(s) => s.trim().parse::<f64>().ok(),
                serde_json::Value::Number(n) => n.as_f64(),
                _ => None,
            }?;
            Some(Quote {
                symbol,
                price: decimal(price)?,
                change_pct: t.change.and_then(percent),
            })
        })
        .collect()
}

/// Every DSE price, from the exchange's home page.
///
/// # Errors
/// See [`MarketError`].
pub async fn dse_quotes(http: &reqwest::Client, e: &Endpoints) -> Result<Vec<Quote>, MarketError> {
    let res = http
        .get(format!("{}/", e.dse))
        .header("Accept", "text/html")
        .header("User-Agent", "Mozilla/5.0 (compatible; Dhabok/1.0)")
        .send()
        .await
        .map_err(|err| {
            tracing::warn!(error = %err, "DSE site request failed");
            MarketError::Unavailable
        })?;
    if !res.status().is_success() {
        return Err(status_error(res.status().as_u16()));
    }
    let html = res.text().await.map_err(|_| MarketError::BadResponse)?;
    let quotes = parse_dse_home(&html);
    if quotes.is_empty() {
        return Err(MarketError::BadResponse);
    }
    Ok(quotes)
}

#[derive(Deserialize)]
struct FinnhubQuote {
    c: Option<f64>,
    dp: Option<f64>,
}

/// One US symbol's price from Finnhub. `None` for a symbol it doesn't know.
///
/// # Errors
/// See [`MarketError`].
pub async fn finnhub_quote(
    http: &reqwest::Client,
    e: &Endpoints,
    api_key: &str,
    symbol: &str,
) -> Result<Option<Quote>, MarketError> {
    let res = http
        .get(format!("{}/api/v1/quote?symbol={symbol}", e.finnhub))
        .header("X-Finnhub-Token", api_key)
        .send()
        .await
        .map_err(|err| {
            tracing::warn!(error = %err, "Finnhub request failed");
            MarketError::Unavailable
        })?;
    if !res.status().is_success() {
        return Err(status_error(res.status().as_u16()));
    }
    let q: FinnhubQuote = res.json().await.map_err(|_| MarketError::BadResponse)?;
    Ok(q.c.and_then(decimal).map(|price| Quote {
        symbol: symbol.to_owned(),
        price,
        change_pct: q.dp.and_then(percent),
    }))
}

#[derive(Deserialize)]
struct FinnhubNews {
    #[serde(default)]
    headline: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    datetime: i64,
}

/// Up to `limit` news headlines about a US company from the last week.
///
/// # Errors
/// See [`MarketError`].
pub async fn finnhub_news(
    http: &reqwest::Client,
    e: &Endpoints,
    api_key: &str,
    symbol: &str,
    limit: usize,
) -> Result<Vec<NewsItem>, MarketError> {
    let day = |d: time::OffsetDateTime| {
        format!("{:04}-{:02}-{:02}", d.year(), u8::from(d.month()), d.day())
    };
    let now = time::OffsetDateTime::now_utc();
    let res = http
        .get(format!(
            "{}/api/v1/company-news?symbol={symbol}&from={}&to={}",
            e.finnhub,
            day(now - time::Duration::days(7)),
            day(now)
        ))
        .header("X-Finnhub-Token", api_key)
        .send()
        .await
        .map_err(|_| MarketError::Unavailable)?;
    if !res.status().is_success() {
        return Err(status_error(res.status().as_u16()));
    }
    let items: Vec<FinnhubNews> = res.json().await.map_err(|_| MarketError::BadResponse)?;
    Ok(items
        .into_iter()
        .filter(|n| !n.headline.trim().is_empty() && n.url.starts_with("https://"))
        .take(limit)
        .map(|n| NewsItem {
            headline: n.headline.chars().take(300).collect(),
            source: n.source.chars().take(80).collect(),
            url: n.url.chars().take(500).collect(),
            published_at: time::OffsetDateTime::from_unix_timestamp(n.datetime)
                .ok()
                .and_then(|t| {
                    t.format(&time::format_description::well_known::Rfc3339)
                        .ok()
                })
                .unwrap_or_default(),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_symbols() {
        assert_eq!(check_symbol(" gp "), Some("GP".to_owned()));
        assert_eq!(check_symbol("BRK.B"), Some("BRK.B".to_owned()));
        assert_eq!(check_symbol("1JANATAMF"), Some("1JANATAMF".to_owned()));
        for bad in ["", "-X", "A B", "AAPL;", "ABCDEFGHIJKLMNOPQRSTU", "ক"] {
            assert_eq!(check_symbol(bad), None, "{bad}");
        }
    }

    #[test]
    fn reads_the_dse_ticker() {
        let html = r#"<script>self.__next_f.push([1,"x:{\"tickerInitial\":[{\"code\":\"GP\",\"price\":\"232.10\",\"change\":-0.129,\"delta\":-0.3},{\"code\":\"BAD CODE\",\"price\":\"1\"},{\"code\":\"ZERO\",\"price\":\"0\"},{\"code\":\"ACI\",\"price\":201.5}],\"x\":1}"])</script>"#;
        assert_eq!(
            parse_dse_home(html),
            vec![
                Quote {
                    symbol: "GP".to_owned(),
                    price: "232.1000".to_owned(),
                    change_pct: Some("-0.1290".to_owned())
                },
                Quote {
                    symbol: "ACI".to_owned(),
                    price: "201.5000".to_owned(),
                    change_pct: None
                },
            ]
        );
        assert!(parse_dse_home("<html>no data</html>").is_empty());
        assert!(parse_dse_home("tickerInitial [ not json ]").is_empty());
    }
}
