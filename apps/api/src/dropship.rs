//! Dropshipping with CJ Dropshipping (API 2.0): get an access token with
//! the organization's API key, search products, read a product and its
//! variants, work out shipping, fetch product pictures, and check added
//! products once a day (cost, stock, still sold).
//!
//! CJ allows about one call a second per account, so calls through one
//! [`Cj`] are spaced out. Its pictures are fetched only from CJ's own hosts
//! at addresses checked public.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sqlx::PgPool;
use tenancy::dropship::{self as store, Checked, ForwardPlan, SupplierAccess, Tracking};
use time::OffsetDateTime;

const BASE: &str = "https://developers.cjdropshipping.com/api2.0/v1";
const TIMEOUT: Duration = Duration::from_secs(20);
/// CJ: at most one call a second.
const SPACING: Duration = Duration::from_millis(1_100);
/// Largest picture fetched.
pub const PICTURE_MAX: usize = 5 * 1024 * 1024;
/// Where products ship from.
pub const SHIP_FROM: &str = "CN";

/// What talking to a supplier needs.
#[derive(Clone, Copy)]
pub struct DropEnv<'a> {
    pub pool: &'a PgPool,
    pub secrets: &'a infrastructure::crypto::SecretBox,
    /// Tests only: CJ is reached at `<test_base>/cj`, pictures may be local,
    /// and calls aren't spaced out.
    pub test_base: Option<&'a str>,
}

/// A CJ API client.
pub struct Cj {
    client: reqwest::Client,
    base: String,
    spaced: bool,
    last: Mutex<Option<Instant>>,
}

/// A product found on CJ.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub id: String,
    pub name: String,
    pub sku: String,
    pub image: Option<String>,
    pub cost_cents: Option<i64>,
    pub stock: Option<i64>,
}

/// A CJ product with its variants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detail {
    pub id: String,
    pub name: String,
    pub description: String,
    pub image: Option<String>,
    pub variants: Vec<Variant>,
}

/// One variant (size, colour, …) of a CJ product.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variant {
    pub id: String,
    pub name: String,
    pub cost_cents: i64,
    pub image: Option<String>,
    pub stock: Option<i32>,
}

/// The cheapest way CJ ships one item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Freight {
    pub name: String,
    pub cents: i64,
    pub days: String,
}

/// US cents of a CJ price: a number, or text like `"3.25"` or
/// `"1.20 -- 3.40"` (the first is taken).
#[must_use]
pub fn usd_cents(v: &Value) -> Option<i64> {
    let text = match v {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        _ => return None,
    };
    let start = text.find(|c: char| c.is_ascii_digit())?;
    let num: String = text[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let (int, frac) = num.split_once('.').unwrap_or((&num, ""));
    if int.is_empty() || int.len() > 7 {
        return None;
    }
    let frac: String = format!("{frac:0<3}").chars().take(3).collect();
    let int: i64 = int.parse().ok()?;
    let thousandths: i64 = frac.parse().ok()?;
    // Round half up to whole cents.
    Some(int * 100 + (thousandths + 5) / 10)
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.trim().to_owned(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// A picture address from CJ (checked again when fetched: CJ's https hosts
/// only).
fn picture_url(v: &Value) -> Option<String> {
    let s = text(v);
    // CJ sometimes lists several pictures as a JSON array in text.
    let s = if s.starts_with('[') {
        serde_json::from_str::<Vec<String>>(&s)
            .ok()?
            .into_iter()
            .next()?
    } else {
        s
    };
    ((s.starts_with("https://") || s.starts_with("http://")) && s.len() <= 1000).then_some(s)
}

/// Products in a search result (`listV2`).
#[must_use]
pub fn found_in(data: &Value) -> Vec<Found> {
    data["content"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|c| c["productList"].as_array().into_iter().flatten())
        .filter_map(|p| {
            let id = text(&p["id"]);
            let name = text(&p["nameEn"]);
            (!id.is_empty() && !name.is_empty()).then(|| Found {
                id,
                name,
                sku: text(&p["sku"]),
                image: picture_url(&p["bigImage"]),
                cost_cents: usd_cents(&p["sellPrice"]),
                stock: p["warehouseInventoryNum"].as_i64(),
            })
        })
        .take(100)
        .collect()
}

/// A product and its variants (`product/query`); `None` when CJ has none.
#[must_use]
pub fn detail_in(data: &Value) -> Option<Detail> {
    let id = text(&data["pid"]);
    if id.is_empty() {
        return None;
    }
    let variants = data["variants"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| {
            let id = text(&v["vid"]);
            let cost = usd_cents(&v["variantSellPrice"])?;
            let stock = v["inventories"].as_array().map(|list| {
                let n: i64 = list
                    .iter()
                    .filter_map(|i| i["totalInventory"].as_i64())
                    .sum();
                i32::try_from(n.clamp(0, 1_000_000)).unwrap_or(0)
            });
            (!id.is_empty()).then(|| Variant {
                id,
                name: text(&v["variantNameEn"]),
                cost_cents: cost,
                image: picture_url(&v["variantImage"]),
                stock,
            })
        })
        .take(200)
        .collect();
    let description = crate::shop_sync::plain_text(&text(&data["description"]));
    Some(Detail {
        id,
        name: text(&data["productNameEn"]),
        description,
        image: picture_url(&data["bigImage"]),
        variants,
    })
}

/// The cheapest shipping option (`freightCalculate`).
#[must_use]
pub fn cheapest(data: &Value) -> Option<Freight> {
    data.as_array()?
        .iter()
        .filter_map(|o| {
            let name = text(&o["logisticName"]);
            let cents = usd_cents(&o["logisticPrice"])?;
            (!name.is_empty()).then(|| Freight {
                name,
                cents,
                days: text(&o["logisticAging"]),
            })
        })
        .min_by_key(|f| f.cents)
}

/// A country's English name for CJ (two letters when not listed).
#[must_use]
pub fn country_name(code: &str) -> &str {
    match code {
        "BD" => "Bangladesh",
        "IN" => "India",
        "PK" => "Pakistan",
        "NP" => "Nepal",
        "LK" => "Sri Lanka",
        "MY" => "Malaysia",
        "SG" => "Singapore",
        "AE" => "United Arab Emirates",
        "SA" => "Saudi Arabia",
        "QA" => "Qatar",
        "GB" => "United Kingdom",
        "US" => "United States",
        "CA" => "Canada",
        "AU" => "Australia",
        other => other,
    }
}

/// The order CJ is sent (`createOrderV2`, created but not paid: the
/// organization pays for it in its CJ account, then CJ ships).
#[must_use]
pub fn order_body(plan: &ForwardPlan) -> Value {
    let to = plan.supplier.ship_to.as_str();
    let clip = |s: &str, n: usize| s.trim().chars().take(n).collect::<String>();
    json!({
        "orderNumber": format!("DHB-{}", plan.order_id),
        "shippingCountryCode": to,
        "shippingCountry": country_name(to),
        "shippingProvince": clip(&plan.province, 50),
        "shippingCity": clip(&plan.city, 50),
        "shippingZip": clip(&plan.zip, 20),
        "shippingAddress": clip(&plan.address, 500),
        "shippingCustomerName": clip(&plan.buyer_name, 50),
        "shippingPhone": clip(&plan.buyer_phone, 40),
        "email": plan.buyer_email.clone().unwrap_or_default(),
        "remark": format!("Order {}", plan.number),
        "logisticName": plan.lines.first().map(|l| l.logistic_name.clone()).unwrap_or_default(),
        "fromCountryCode": SHIP_FROM,
        "platform": "Api",
        "products": plan.lines.iter().map(|l| json!({
            "vid": l.supplier_variant_id, "quantity": l.quantity,
        })).collect::<Vec<_>>(),
    })
}

/// What CJ says about an order (`getOrderDetail`).
#[must_use]
pub fn tracking_in(data: &Value) -> Option<Tracking> {
    let status = text(&data["orderStatus"]);
    if status.is_empty() {
        return None;
    }
    let some = |v: &Value| Some(text(v)).filter(|s| !s.is_empty());
    Some(Tracking {
        status,
        track_number: some(&data["trackNumber"]),
        tracking_url: some(&data["trackingUrl"]),
        logistic_name: some(&data["logisticName"]),
    })
}

impl Cj {
    /// A client for CJ (or the test stand-in).
    ///
    /// # Errors
    /// `"unavailable"` when the HTTP client can't be built.
    pub fn new(test_base: Option<&str>) -> Result<Self, &'static str> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(TIMEOUT)
            .https_only(test_base.is_none())
            .user_agent("DhabokAI-Shop/1.0")
            .build()
            .map_err(|_| "unavailable")?;
        Ok(Self {
            client,
            base: test_base.map_or_else(|| BASE.to_owned(), |b| format!("{b}/cj/api2.0/v1")),
            spaced: test_base.is_none(),
            last: Mutex::new(None),
        })
    }

    async fn call(
        &self,
        post: bool,
        path: &str,
        token: Option<&str>,
        query: &[(&str, String)],
        body: Option<Value>,
    ) -> Result<Value, &'static str> {
        // Book the next free slot, then wait for it.
        let wait = {
            let mut last = self
                .last
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let now = Instant::now();
            let slot = match *last {
                Some(at) if self.spaced => (at + SPACING).max(now),
                _ => now,
            };
            *last = Some(slot);
            slot - now
        };
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
        let url = url::Url::parse_with_params(
            &format!("{}/{path}", self.base),
            query.iter().map(|(k, v)| (*k, v.as_str())),
        )
        .map_err(|_| "unavailable")?;
        let mut req = if post {
            self.client.post(url).json(&body.unwrap_or(Value::Null))
        } else {
            self.client.get(url)
        };
        if let Some(t) = token {
            req = req.header("CJ-Access-Token", t);
        }
        let res = req.send().await.map_err(|_| "unreachable")?;
        match res.status().as_u16() {
            200..=299 => {}
            401 | 403 => return Err("credentials_rejected"),
            429 => return Err("rate_limited"),
            _ => return Err("supplier_error"),
        }
        let bytes = res.bytes().await.map_err(|_| "unreachable")?;
        if bytes.len() > 10 * 1024 * 1024 {
            return Err("bad_response");
        }
        let v: Value = serde_json::from_slice(&bytes).map_err(|_| "bad_response")?;
        let ok = v["code"].as_i64() == Some(200)
            && v["result"].as_bool() != Some(false)
            && v["success"].as_bool() != Some(false);
        if ok {
            return Ok(v["data"].clone());
        }
        Err(match v["code"].as_i64() {
            Some(1_600_001..=1_600_003) => "credentials_rejected",
            Some(1_600_200) => "rate_limited",
            _ => "supplier_error",
        })
    }

    /// An access token and when it expires, for an API key.
    ///
    /// # Errors
    /// A short code (`credentials_rejected`, `unreachable`, …).
    pub async fn token(&self, api_key: &str) -> Result<(String, OffsetDateTime), &'static str> {
        let data = self
            .call(
                true,
                "authentication/getAccessToken",
                None,
                &[],
                Some(json!({ "apiKey": api_key })),
            )
            .await?;
        let token = text(&data["accessToken"]);
        if token.is_empty() || token.len() > 2000 {
            return Err("bad_response");
        }
        let now = OffsetDateTime::now_utc();
        let expires = OffsetDateTime::parse(
            &text(&data["accessTokenExpiryDate"]),
            &time::format_description::well_known::Rfc3339,
        )
        .ok()
        .filter(|e| *e > now)
        .unwrap_or(now + time::Duration::days(7))
        .min(now + time::Duration::days(180));
        Ok((token, expires))
    }

    /// Products matching words (a page of up to 20).
    ///
    /// # Errors
    /// A short code.
    pub async fn search(
        &self,
        token: &str,
        words: &str,
        page: u32,
    ) -> Result<(Vec<Found>, u32), &'static str> {
        let data = self
            .call(
                false,
                "product/listV2",
                Some(token),
                &[
                    ("keyWord", words.to_owned()),
                    ("page", page.to_string()),
                    ("size", "20".to_owned()),
                ],
                None,
            )
            .await?;
        let pages = data["totalPages"]
            .as_u64()
            .map_or(1, |p| u32::try_from(p.min(1000)).unwrap_or(1));
        Ok((found_in(&data), pages))
    }

    /// A product and its variants; `None` when CJ no longer has it.
    ///
    /// # Errors
    /// A short code.
    pub async fn product(&self, token: &str, id: &str) -> Result<Option<Detail>, &'static str> {
        let data = self
            .call(
                false,
                "product/query",
                Some(token),
                &[("pid", id.to_owned())],
                None,
            )
            .await?;
        Ok(detail_in(&data))
    }

    /// Creates an order at CJ; returns CJ's order id. Sending the same
    /// order again returns the same order.
    ///
    /// # Errors
    /// A short code.
    pub async fn create_order(&self, token: &str, body: &Value) -> Result<String, &'static str> {
        let data = self
            .call(
                true,
                "shopping/order/createOrderV2",
                Some(token),
                &[],
                Some(body.clone()),
            )
            .await?;
        let id = text(&data["orderId"]);
        if id.is_empty() {
            return Err("bad_response");
        }
        Ok(id)
    }

    /// What CJ says about one of its orders.
    ///
    /// # Errors
    /// A short code.
    pub async fn order(&self, token: &str, id: &str) -> Result<Tracking, &'static str> {
        let data = self
            .call(
                false,
                "shopping/order/getOrderDetail",
                Some(token),
                &[("orderId", id.to_owned())],
                None,
            )
            .await?;
        tracking_in(&data).ok_or("bad_response")
    }

    /// The cheapest way to ship one of a variant.
    ///
    /// # Errors
    /// `no_shipping` when CJ can't ship it there; other short codes.
    pub async fn freight(
        &self,
        token: &str,
        from: &str,
        to: &str,
        variant: &str,
    ) -> Result<Freight, &'static str> {
        let data = self
            .call(
                true,
                "logistic/freightCalculate",
                Some(token),
                &[],
                Some(json!({
                    "startCountryCode": from, "endCountryCode": to,
                    "products": [{ "quantity": 1, "vid": variant }],
                })),
            )
            .await?;
        cheapest(&data).ok_or("no_shipping")
    }
}

/// A usable access token for a supplier: the saved one while it lasts,
/// otherwise (or with `fresh`) a new one got with the saved key and saved.
///
/// # Errors
/// A short code (`secret_unreadable`, `credentials_rejected`, …).
pub async fn token_for(
    env: DropEnv<'_>,
    cj: &Cj,
    access: &SupplierAccess,
    fresh: bool,
) -> Result<String, &'static str> {
    let ctx = |what| store::secret_context(access.tenant_id, &access.provider, what);
    let soon = OffsetDateTime::now_utc() + time::Duration::hours(1);
    if !fresh
        && let (Some(sealed), Some(expires)) = (&access.token_sealed, access.token_expires_at)
        && expires > soon
        && let Some(t) = env
            .secrets
            .open(sealed, &ctx("token"))
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
    {
        return Ok(t);
    }
    let key = env
        .secrets
        .open(&access.api_key_sealed, &ctx("key"))
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .ok_or("secret_unreadable")?;
    let (token, expires) = cj.token(&key).await?;
    let sealed = env
        .secrets
        .seal(token.as_bytes(), &ctx("token"))
        .map_err(|_| "unavailable")?;
    if let Err(e) = store::save_token(
        env.pool,
        access.tenant_id,
        &access.provider,
        &sealed,
        expires,
    )
    .await
    {
        tracing::warn!(error = %e, "saving a supplier token failed");
    }
    Ok(token)
}

/// Records a rejected key on the supplier (after [`with_token!`]).
pub async fn note_rejected(env: DropEnv<'_>, access: &SupplierAccess, code: Option<&str>) {
    if code == Some("credentials_rejected") {
        let _ = store::supplier_error(
            env.pool,
            access.tenant_id,
            &access.provider,
            Some("credentials_rejected"),
        )
        .await;
    }
}

/// `with_token!(env, cj, access, |t| call(t))`: runs the call with a token;
/// when CJ rejects a saved token, once more with a new one. A rejected key
/// is recorded on the supplier. Evaluates to the call's result.
macro_rules! with_token {
    ($env:expr, $cj:expr, $access:expr, |$t:ident| $call:expr) => {{
        let mut out = match $crate::dropship::token_for($env, $cj, $access, false).await {
            Ok($t) => $call.await,
            Err(e) => Err(e),
        };
        if out.as_ref().err() == Some(&"credentials_rejected") {
            out = match $crate::dropship::token_for($env, $cj, $access, true).await {
                Ok($t) => $call.await,
                Err(e) => Err(e),
            };
        }
        $crate::dropship::note_rejected($env, $access, out.as_ref().err().copied()).await;
        out
    }};
}
pub(crate) use with_token;

/// Whether a picture address is one of CJ's (or local, in tests).
#[must_use]
pub fn picture_host_ok(url: &url::Url, allow_local: bool) -> bool {
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    (url.scheme() == "https"
        && (host == "cjdropshipping.com" || host.ends_with(".cjdropshipping.com")))
        || (allow_local && url.scheme() == "http" && host == "127.0.0.1")
}

/// Fetches a CJ product picture (JPEG or PNG, at most 5 MB): its bytes and
/// type.
///
/// # Errors
/// `blocked_address`, `unreachable`, `not_a_picture`, `too_large`.
pub async fn fetch_picture(
    address: &str,
    allow_local: bool,
) -> Result<(axum::body::Bytes, &'static str), &'static str> {
    let url = url::Url::parse(address).map_err(|_| "blocked_address")?;
    if !picture_host_ok(&url, allow_local) {
        return Err("blocked_address");
    }
    let client = crate::shop_sync::pinned(&url, allow_local).await?;
    let mut res = client.get(url).send().await.map_err(|_| "unreachable")?;
    if !res.status().is_success() {
        return Err("unreachable");
    }
    let mut body = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|_| "unreachable")? {
        body.extend_from_slice(&chunk);
        if body.len() > PICTURE_MAX {
            return Err("too_large");
        }
    }
    let kind = crate::routes::social::picture_type(&body).ok_or("not_a_picture")?;
    Ok((body.into(), kind))
}

/// Checks the products that are due (cost, stock, still sold); returns how
/// many were tried.
pub async fn check_pass(env: DropEnv<'_>) -> usize {
    let due = match store::claim_checks(env.pool, 10).await {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!(error = %e, "listing supplier checks failed");
            return 0;
        }
    };
    let Ok(cj) = Cj::new(env.test_base) else {
        return 0;
    };
    for d in &due {
        let target = match store::check_target(env.pool, d).await {
            Ok(t) => t,
            Err(e) => {
                tracing::info!(error = %e, "a supplied product can't be checked");
                continue;
            }
        };
        let product = target.supplier_product_id.clone();
        let got = with_token!(env, &cj, &target.supplier, |t| cj.product(&t, &product));
        let result = match got {
            Ok(None) => Ok(Checked::Gone),
            Ok(Some(detail)) => Ok(detail
                .variants
                .iter()
                .find(|v| v.id == target.supplier_variant_id)
                .map_or(Checked::Gone, |v| Checked::Found {
                    cost_cents: v.cost_cents,
                    stock: v.stock,
                })),
            Err(code) => Err(code),
        };
        let saved = match result {
            Ok(checked) => store::apply_check(env.pool, &target, d.product_id, &checked).await,
            Err(code) => store::check_failed(env.pool, d.tenant_id, d.product_id, code).await,
        };
        if let Err(e) = saved {
            tracing::warn!(error = %e, "saving a supplier check failed");
        }
    }
    due.len()
}

/// Sends an order to the supplier (after [`store::start_forward`]) and
/// records how it went; returns the supplier's order id.
///
/// # Errors
/// A short code (also recorded on the order).
pub async fn forward(env: DropEnv<'_>, plan: &ForwardPlan) -> Result<String, &'static str> {
    let cj = Cj::new(env.test_base)?;
    let body = order_body(plan);
    let sent = with_token!(env, &cj, &plan.supplier, |t| cj.create_order(&t, &body));
    let outcome = sent.as_deref().map_err(|e| *e);
    if let Err(e) = store::finish_forward(
        env.pool,
        plan.supplier.tenant_id,
        plan.order_id,
        &plan.supplier.provider,
        outcome,
    )
    .await
    {
        tracing::warn!(error = %e, "recording a supplier order failed");
    }
    sent
}

/// Reads the tracking of sent orders that are due; returns how many were
/// tried.
pub async fn tracking_pass(env: DropEnv<'_>) -> usize {
    let due = match store::claim_tracking(env.pool, 10).await {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!(error = %e, "listing supplier orders failed");
            return 0;
        }
    };
    let Ok(cj) = Cj::new(env.test_base) else {
        return 0;
    };
    for d in &due {
        let (supplier, id) = match store::tracking_target(env.pool, d).await {
            Ok(t) => t,
            Err(e) => {
                tracing::info!(error = %e, "a supplier order can't be tracked");
                continue;
            }
        };
        match with_token!(env, &cj, &supplier, |t| cj.order(&t, &id)) {
            Ok(t) => {
                if let Err(e) = store::apply_tracking(env.pool, d, &t).await {
                    tracing::warn!(error = %e, "saving supplier tracking failed");
                }
            }
            Err(code) => tracing::info!(code, "reading supplier tracking failed"),
        }
    }
    due.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prices_are_read_exactly() {
        assert_eq!(usd_cents(&json!(3.25)), Some(325));
        assert_eq!(usd_cents(&json!("12.5")), Some(1_250));
        assert_eq!(usd_cents(&json!("1.20 -- 3.40")), Some(120));
        assert_eq!(usd_cents(&json!("0.995")), Some(100));
        assert_eq!(usd_cents(&json!(7)), Some(700));
        assert_eq!(usd_cents(&json!("free")), None);
        assert_eq!(usd_cents(&Value::Null), None);
    }

    #[test]
    fn responses_are_read() {
        let list = json!({ "totalPages": 3, "content": [{ "productList": [
            { "id": "P1", "nameEn": "LED strip", "sku": "CJ1", "bigImage": "https://cf.cjdropshipping.com/a.jpg",
              "sellPrice": "2.10", "warehouseInventoryNum": 900 },
            { "id": "", "nameEn": "No id" }
        ]}]});
        let found = found_in(&list);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].cost_cents, Some(210));
        assert_eq!(
            found[0].image.as_deref(),
            Some("https://cf.cjdropshipping.com/a.jpg")
        );

        let detail = json!({ "pid": "P1", "productNameEn": "LED strip", "description": "<p>5 m &amp; remote</p>",
        "bigImage": "[\"https://cf.cjdropshipping.com/b.jpg\"]",
        "variants": [
            { "vid": "V1", "variantNameEn": "5 m", "variantSellPrice": 2.1,
              "inventories": [{ "totalInventory": 10 }, { "totalInventory": 5 }] },
            { "vid": "V2", "variantNameEn": "No price" }
        ]});
        let d = detail_in(&detail).unwrap_or_else(|| panic!("detail"));
        assert_eq!(d.description, "5 m & remote");
        assert_eq!(
            d.image.as_deref(),
            Some("https://cf.cjdropshipping.com/b.jpg")
        );
        assert_eq!(d.variants.len(), 1);
        assert_eq!(d.variants[0].stock, Some(15));
        assert_eq!(detail_in(&Value::Null), None);

        let freight = json!([
            { "logisticName": "CJPacket", "logisticPrice": 4.5, "logisticAging": "10-15" },
            { "logisticName": "YunExpress", "logisticPrice": 3.2, "logisticAging": "12-20" }
        ]);
        assert_eq!(
            cheapest(&freight),
            Some(Freight {
                name: "YunExpress".into(),
                cents: 320,
                days: "12-20".into()
            })
        );
    }

    #[test]
    fn tracking_is_read() {
        let t = tracking_in(&json!({ "orderStatus": "SHIPPED", "trackNumber": "YT123",
            "trackingUrl": "https://t.17track.net/YT123", "logisticName": "YunExpress" }));
        assert_eq!(
            t.map(|t| (t.status, t.track_number)),
            Some(("SHIPPED".to_owned(), Some("YT123".to_owned())))
        );
        assert_eq!(tracking_in(&json!({})), None);
        assert_eq!(country_name("BD"), "Bangladesh");
        assert_eq!(country_name("ZZ"), "ZZ");
    }

    #[test]
    fn pictures_come_only_from_cj() {
        let ok =
            |s: &str| picture_host_ok(&url::Url::parse(s).unwrap_or_else(|e| panic!("{e}")), false);
        assert!(ok("https://cf.cjdropshipping.com/x.jpg"));
        assert!(!ok("https://cjdropshipping.com.evil.com/x.jpg"));
        assert!(!ok("http://cf.cjdropshipping.com/x.jpg"));
        assert!(!ok("https://example.com/x.jpg"));
    }
}
