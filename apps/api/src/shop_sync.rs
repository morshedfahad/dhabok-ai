//! Keeping a shop's products in step with a Shopify or WooCommerce store
//! (shop step F). Products are read only; nothing is written to the store.
//!
//! - Shopify: a custom app's Admin API access token (`read_products`,
//!   `read_inventory`); the store is `name.myshopify.com`.
//! - WooCommerce: a REST API key (read) for the store's https address.
//!
//! WooCommerce addresses are the organization's own, so every request is
//! checked: https only, the host must resolve to public addresses only, and
//! the connection is pinned to the addresses that were checked (no
//! redirects), like the HTTP tool.

use std::net::SocketAddr;
use std::time::Duration;

use base64::Engine as _;
use serde_json::Value;
use sqlx::PgPool;
use tenancy::shop::{self as store, ExternalProduct, SyncTarget};

/// Most products read from one store.
const MAX_PRODUCTS: usize = 2000;
const TIMEOUT: Duration = Duration::from_secs(20);
const SHOPIFY_VERSION: &str = "2026-10";

/// What a sync needs.
#[derive(Clone, Copy)]
pub struct SyncEnv<'a> {
    pub pool: &'a PgPool,
    pub secrets: &'a infrastructure::crypto::SecretBox,
    /// Tests only: Shopify is reached here, and local addresses are allowed.
    pub test_base: Option<&'a str>,
}

/// The sealing context of a connection's secret.
#[must_use]
pub fn secret_context(tenant_id: uuid::Uuid, provider: &str) -> String {
    format!("shop_sync:{tenant_id}:{provider}")
}

/// Checks and normalises a store address: `name.myshopify.com` for
/// Shopify, an `https://host[/path]` address for WooCommerce.
///
/// # Errors
/// `"invalid_address"`.
pub fn normalize(provider: &str, raw: &str, allow_local: bool) -> Result<String, &'static str> {
    let raw = raw.trim();
    match provider {
        "shopify" => {
            let host = raw
                .trim_start_matches("https://")
                .trim_start_matches("http://")
                .split('/')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase();
            let name = host.strip_suffix(".myshopify.com").unwrap_or_default();
            let ok = !name.is_empty()
                && name.len() <= 60
                && name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                && !name.starts_with('-');
            if ok { Ok(host) } else { Err("invalid_address") }
        }
        "woocommerce" => {
            let url = url::Url::parse(raw).map_err(|_| "invalid_address")?;
            let scheme_ok = url.scheme() == "https" || (allow_local && url.scheme() == "http");
            if !scheme_ok
                || url.host_str().is_none()
                || !url.username().is_empty()
                || url.password().is_some()
                || url.query().is_some()
                || url.fragment().is_some()
            {
                return Err("invalid_address");
            }
            let text = url.as_str().trim_end_matches('/').to_owned();
            if text.len() > 300 {
                return Err("invalid_address");
            }
            Ok(text)
        }
        _ => Err("invalid_address"),
    }
}

/// A client that reaches only `url`'s host, at addresses checked public.
pub(crate) async fn pinned(
    url: &url::Url,
    allow_local: bool,
) -> Result<reqwest::Client, &'static str> {
    let host = url.host_str().ok_or("invalid_address")?.to_owned();
    let port = url.port_or_known_default().unwrap_or(443);
    let addrs: Vec<SocketAddr> =
        match tokio::time::timeout(TIMEOUT, tokio::net::lookup_host((host.as_str(), port))).await {
            Ok(Ok(a)) => a.collect(),
            _ => return Err("unreachable"),
        };
    let allowed =
        |a: &SocketAddr| ai::tools::is_public(a.ip()) || (allow_local && a.ip().is_loopback());
    if addrs.is_empty() || !addrs.iter().all(allowed) {
        return Err("blocked_address");
    }
    reqwest::Client::builder()
        .resolve_to_addrs(&host, &addrs)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(TIMEOUT)
        .https_only(!allow_local)
        .user_agent("DhabokAI-Shop/1.0")
        .build()
        .map_err(|_| "unreachable")
}

async fn get_json(
    req: reqwest::RequestBuilder,
) -> Result<(reqwest::header::HeaderMap, Value), &'static str> {
    let res = req.send().await.map_err(|_| "unreachable")?;
    let status = res.status().as_u16();
    let headers = res.headers().clone();
    match status {
        200..=299 => {}
        401 | 403 => return Err("credentials_rejected"),
        404 => return Err("not_found"),
        429 => return Err("rate_limited"),
        _ => return Err("store_error"),
    }
    let bytes = res.bytes().await.map_err(|_| "unreachable")?;
    if bytes.len() > 20 * 1024 * 1024 {
        return Err("bad_response");
    }
    let v = serde_json::from_slice(&bytes).map_err(|_| "bad_response")?;
    Ok((headers, v))
}

/// Text from a store's HTML description: tags dropped, common entities
/// read, spaces tidied.
#[must_use]
pub fn plain_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "‹")
        .replace("&gt;", "›")
        .replace("&quot;", "\"")
        .replace("&#39;", "'");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn price(v: &Value) -> Option<i64> {
    let text = match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    // "19.990" → keep two decimals when the rest are zeros.
    let text = match text.split_once('.') {
        Some((i, f)) if f.len() > 2 && f[2..].bytes().all(|b| b == b'0') => {
            format!("{i}.{}", &f[..2])
        }
        _ => text,
    };
    store::to_minor(&text, false)
}

/// Shopify products into the shop's shape (the first variant's price;
/// stock summed when Shopify counts it).
#[must_use]
pub fn from_shopify(v: &Value) -> Vec<ExternalProduct> {
    v.get("products")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let id = p.get("id").map(|i| match i {
                Value::Number(n) => n.to_string(),
                other => other.as_str().unwrap_or_default().to_owned(),
            })?;
            let variants = p.get("variants").and_then(Value::as_array)?;
            let first = variants.first()?;
            let counted =
                first.get("inventory_management").and_then(Value::as_str) == Some("shopify");
            let stock = counted.then(|| {
                let sum: i64 = variants
                    .iter()
                    .filter_map(|v| v.get("inventory_quantity").and_then(Value::as_i64))
                    .map(|q| q.max(0))
                    .sum();
                i32::try_from(sum).unwrap_or(i32::MAX)
            });
            Some(ExternalProduct {
                external_id: id,
                name: p
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                description: plain_text(
                    p.get("body_html")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                ),
                price_minor: price(first.get("price")?)?,
                stock,
                active: p.get("status").and_then(Value::as_str) == Some("active"),
            })
        })
        .collect()
}

/// WooCommerce products into the shop's shape.
#[must_use]
pub fn from_woocommerce(v: &Value) -> Vec<ExternalProduct> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let id = p.get("id").and_then(Value::as_i64)?.to_string();
            let managed = p.get("manage_stock").and_then(Value::as_bool) == Some(true);
            let stock = managed.then(|| {
                p.get("stock_quantity")
                    .and_then(Value::as_i64)
                    .map_or(0, |q| i32::try_from(q.max(0)).unwrap_or(i32::MAX))
            });
            let description = p
                .get("short_description")
                .and_then(Value::as_str)
                .filter(|d| !d.trim().is_empty())
                .or_else(|| p.get("description").and_then(Value::as_str))
                .unwrap_or_default();
            Some(ExternalProduct {
                external_id: id,
                name: plain_text(p.get("name").and_then(Value::as_str).unwrap_or_default()),
                description: plain_text(description),
                price_minor: price(p.get("price")?)?,
                stock,
                active: p.get("status").and_then(Value::as_str) == Some("publish")
                    && p.get("purchasable").and_then(Value::as_bool) != Some(false),
            })
        })
        .collect()
}

/// The `rel="next"` address in a `Link` header.
fn next_link(headers: &reqwest::header::HeaderMap) -> Option<String> {
    let link = headers.get(reqwest::header::LINK)?.to_str().ok()?;
    link.split(',').find_map(|part| {
        let (url, rel) = part.split_once(';')?;
        rel.contains("rel=\"next\"").then(|| {
            url.trim()
                .trim_start_matches('<')
                .trim_end_matches('>')
                .to_owned()
        })
    })
}

/// Reads the store's products.
///
/// # Errors
/// A short code: `invalid_address`, `unreachable`, `blocked_address`,
/// `credentials_rejected`, `not_found`, `rate_limited`, `store_error`,
/// `bad_response`, `secret_unreadable`.
pub async fn fetch(
    env: SyncEnv<'_>,
    target: &SyncTarget,
) -> Result<Vec<ExternalProduct>, &'static str> {
    let secret = env
        .secrets
        .open(
            &target.secret_sealed,
            &secret_context(target.tenant_id, &target.provider),
        )
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .ok_or("secret_unreadable")?;
    let allow_local = env.test_base.is_some();
    let mut out = Vec::new();
    match target.provider.as_str() {
        "shopify" => {
            let base = env.test_base.map_or_else(
                || format!("https://{}", target.store_url),
                |b| format!("{b}/shopify/{}", target.store_url),
            );
            let mut next = Some(format!(
                "{base}/admin/api/{SHOPIFY_VERSION}/products.json?limit=250&fields=id,title,body_html,status,variants"
            ));
            let first_host = url::Url::parse(next.as_deref().unwrap_or_default())
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned));
            while let Some(address) = next.take() {
                let url = url::Url::parse(&address).map_err(|_| "bad_response")?;
                // Follow pages on the same store only.
                if url.host_str().map(str::to_owned) != first_host {
                    return Err("bad_response");
                }
                let client = pinned(&url, allow_local).await?;
                let (headers, v) =
                    get_json(client.get(url).header("X-Shopify-Access-Token", &secret)).await?;
                out.extend(from_shopify(&v));
                if out.len() < MAX_PRODUCTS {
                    next = next_link(&headers);
                }
            }
        }
        "woocommerce" => {
            let key = target.api_key.as_deref().ok_or("credentials_rejected")?;
            let auth = base64::engine::general_purpose::STANDARD.encode(format!("{key}:{secret}"));
            for page in 1..=20 {
                let url = url::Url::parse(&format!(
                    "{}/wp-json/wc/v3/products?per_page=100&page={page}",
                    target.store_url
                ))
                .map_err(|_| "invalid_address")?;
                let client = pinned(&url, allow_local).await?;
                let (_, v) = get_json(
                    client
                        .get(url)
                        .header("Authorization", format!("Basic {auth}")),
                )
                .await?;
                let count = v.as_array().map_or(0, Vec::len);
                out.extend(from_woocommerce(&v));
                if count < 100 || out.len() >= MAX_PRODUCTS {
                    break;
                }
            }
        }
        _ => return Err("invalid_address"),
    }
    out.truncate(MAX_PRODUCTS);
    Ok(out)
}

/// Syncs one connection; returns how many products were kept.
///
/// # Errors
/// The failure code (also recorded on the connection).
pub async fn sync_one(env: SyncEnv<'_>, target: &SyncTarget) -> Result<usize, String> {
    match fetch(env, target).await {
        Ok(products) => store::apply_sync(env.pool, target, &products)
            .await
            .map_err(|e| {
                tracing::warn!(error = %e, "keeping synced products failed");
                "unavailable".to_owned()
            }),
        Err(code) => {
            if let Err(e) = store::sync_failed(env.pool, target, code).await {
                tracing::warn!(error = %e, "recording a failed shop sync failed");
            }
            Err(code.to_owned())
        }
    }
}

/// Syncs the connections that are due; returns how many were tried.
pub async fn sync_pass(env: SyncEnv<'_>) -> usize {
    let due = match store::claim_syncs(env.pool, 5).await {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!(error = %e, "listing shop syncs failed");
            return 0;
        }
    };
    for target in &due {
        if let Err(code) = sync_one(env, target).await {
            tracing::info!(provider = %target.provider, code, "a shop sync failed");
        }
    }
    due.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn addresses_are_checked() {
        assert_eq!(
            normalize(
                "shopify",
                "https://Rahim-Fashion.myshopify.com/admin",
                false
            ),
            Ok("rahim-fashion.myshopify.com".to_owned())
        );
        assert!(normalize("shopify", "evil.com", false).is_err());
        assert!(normalize("shopify", "a.myshopify.com.evil.com", false).is_err());
        assert_eq!(
            normalize("woocommerce", "https://shop.example.com/", false),
            Ok("https://shop.example.com".to_owned())
        );
        assert!(normalize("woocommerce", "http://shop.example.com", false).is_err());
        assert!(normalize("woocommerce", "https://u:p@shop.example.com", false).is_err());
    }

    #[test]
    fn products_are_read() {
        let shopify = json!({ "products": [
            { "id": 11, "title": "Panjabi", "body_html": "<p>Cotton &amp; silk</p>", "status": "active",
              "variants": [{ "price": "1500.00", "inventory_management": "shopify", "inventory_quantity": 3 },
                           { "price": "1600.00", "inventory_management": "shopify", "inventory_quantity": -1 }] },
            { "id": 12, "title": "Draft", "status": "draft", "variants": [{ "price": "10" }] },
            { "id": 13, "title": "No variants", "status": "active", "variants": [] }
        ]});
        let got = from_shopify(&shopify);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].description, "Cotton & silk");
        assert_eq!(
            (got[0].price_minor, got[0].stock, got[0].active),
            (150_000, Some(3), true)
        );
        assert_eq!((got[1].stock, got[1].active), (None, false));
        let woo = json!([
            { "id": 7, "name": "Cap", "price": "250", "status": "publish", "manage_stock": true,
              "stock_quantity": 4, "short_description": "<b>Blue</b>" },
            { "id": 8, "name": "Free", "price": "", "status": "publish" }
        ]);
        let got = from_woocommerce(&woo);
        assert_eq!(got.len(), 1);
        assert_eq!(
            (
                got[0].price_minor,
                got[0].stock,
                got[0].description.as_str()
            ),
            (25_000, Some(4), "Blue")
        );
    }
}
