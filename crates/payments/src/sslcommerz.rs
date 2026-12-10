//! SSLCommerz (Bangladesh): cards, bKash, Nagad, Rocket and internet banking.
//!
//! 1. [`SslCommerz::checkout`] opens a payment session and returns the
//!    payment page (`GatewayPageURL`).
//! 2. SSLCommerz sends the customer back with a form POST, and also calls
//!    our IPN address. Neither is trusted on its own: the `val_id` they carry
//!    is checked with SSLCommerz's validation API ([`SslCommerz::validate`]),
//!    including our order id, amount and currency.

use serde::Deserialize;

use crate::{Checkout, OrderRequest, PaymentError, Verdict, money};

/// A store, by its id and password.
#[derive(Clone)]
pub struct SslCommerz {
    pub base: String,
    pub store_id: String,
    pub store_password: String,
}

impl std::fmt::Debug for SslCommerz {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SslCommerz")
            .field("base", &self.base)
            .field("store_id", &self.store_id)
            .finish_non_exhaustive()
    }
}

/// The addresses SSLCommerz sends the customer (and its IPN) to.
#[derive(Clone, Debug)]
pub struct Callbacks {
    pub success: String,
    pub fail: String,
    pub cancel: String,
    pub ipn: String,
}

#[derive(Deserialize)]
struct InitResponse {
    #[serde(default)]
    status: String,
    #[serde(default, rename = "GatewayPageURL")]
    gateway_page_url: Option<String>,
    #[serde(default)]
    sessionkey: Option<String>,
    #[serde(default)]
    failedreason: Option<String>,
}

#[derive(Deserialize)]
struct Validation {
    #[serde(default)]
    status: String,
    #[serde(default)]
    tran_id: Option<String>,
    #[serde(default)]
    val_id: Option<String>,
    /// The currency the order was made in, and its amount there.
    #[serde(default)]
    currency_type: Option<String>,
    #[serde(default)]
    currency_amount: Option<String>,
}

/// What is being paid for, as SSLCommerz asks.
#[derive(Clone, Debug)]
pub struct Goods<'a> {
    pub category: &'a str,
    /// `non-physical-goods` or `physical-goods`.
    pub profile: &'a str,
    /// `NO` or `Courier`.
    pub shipping: &'a str,
    pub items: u32,
    pub address: &'a str,
    pub city: &'a str,
    pub phone: &'a str,
}

impl Goods<'static> {
    /// Credits (Dhabok doesn't ask buyers of credits for an address).
    pub const CREDITS: Self = Self {
        category: "Credits",
        profile: "non-physical-goods",
        shipping: "NO",
        items: 1,
        address: "N/A",
        city: "N/A",
        phone: "N/A",
    };
}

/// Whether a store id looks like one (letters, digits, `_`, `-`).
#[must_use]
pub fn valid_store_id(id: &str) -> bool {
    (3..=100).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

impl SslCommerz {
    /// Opens a payment session.
    ///
    /// # Errors
    /// [`PaymentError`].
    pub async fn checkout(
        &self,
        http: &reqwest::Client,
        order: &OrderRequest<'_>,
        callbacks: &Callbacks,
    ) -> Result<Checkout, PaymentError> {
        self.checkout_for(http, order, callbacks, &Goods::CREDITS)
            .await
    }

    /// Opens a payment session for goods (a shop order).
    ///
    /// # Errors
    /// [`PaymentError`].
    pub async fn checkout_for(
        &self,
        http: &reqwest::Client,
        order: &OrderRequest<'_>,
        callbacks: &Callbacks,
        goods: &Goods<'_>,
    ) -> Result<Checkout, PaymentError> {
        let amount = money::from_minor(order.minor);
        let items = goods.items.to_string();
        let body = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("store_id", &self.store_id)
            .append_pair("store_passwd", &self.store_password)
            .append_pair("total_amount", &amount)
            .append_pair("currency", order.currency)
            .append_pair("tran_id", order.order_id)
            .append_pair("success_url", &callbacks.success)
            .append_pair("fail_url", &callbacks.fail)
            .append_pair("cancel_url", &callbacks.cancel)
            .append_pair("ipn_url", &callbacks.ipn)
            .append_pair("product_name", order.description)
            .append_pair("product_category", goods.category)
            .append_pair("product_profile", goods.profile)
            .append_pair("shipping_method", goods.shipping)
            .append_pair("num_of_item", &items)
            .append_pair("cus_name", order.customer_name)
            .append_pair("cus_email", order.customer_email)
            .append_pair("cus_add1", goods.address)
            .append_pair("cus_city", goods.city)
            .append_pair("cus_country", "Bangladesh")
            .append_pair("cus_phone", goods.phone)
            .append_pair("value_a", order.order_id)
            .finish();
        let res = http
            .post(format!("{}/gwprocess/v4/api.php", self.base))
            .header("content-type", "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .await
            .map_err(|_| PaymentError::Unavailable)?;
        if res.status().is_server_error() {
            return Err(PaymentError::Unavailable);
        }
        let text = res.text().await.map_err(|_| PaymentError::Unavailable)?;
        let init: InitResponse =
            serde_json::from_str(&text).map_err(|_| PaymentError::BadResponse)?;
        match (init.status.as_str(), init.gateway_page_url, init.sessionkey) {
            ("SUCCESS", Some(url), Some(key)) if !url.is_empty() => Ok(Checkout {
                redirect_url: url,
                reference: key,
            }),
            _ => {
                let reason = init.failedreason.unwrap_or_default();
                if reason.to_ascii_lowercase().contains("store") {
                    Err(PaymentError::CredentialsRejected)
                } else {
                    Err(PaymentError::Rejected(reason))
                }
            }
        }
    }

    /// Checks a `val_id` with SSLCommerz.
    ///
    /// # Errors
    /// [`PaymentError`].
    pub async fn validate(
        &self,
        http: &reqwest::Client,
        val_id: &str,
    ) -> Result<Verdict, PaymentError> {
        if val_id.is_empty()
            || val_id.len() > 100
            || !val_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Ok(Verdict::NotPaid);
        }
        let mut url = url::Url::parse(&format!(
            "{}/validator/api/validationserverAPI.php",
            self.base
        ))
        .map_err(|_| PaymentError::BadResponse)?;
        url.query_pairs_mut()
            .append_pair("val_id", val_id)
            .append_pair("store_id", &self.store_id)
            .append_pair("store_passwd", &self.store_password)
            .append_pair("v", "1")
            .append_pair("format", "json");
        let res = http
            .get(url)
            .send()
            .await
            .map_err(|_| PaymentError::Unavailable)?;
        if res.status().is_server_error() {
            return Err(PaymentError::Unavailable);
        }
        let text = res.text().await.map_err(|_| PaymentError::Unavailable)?;
        let v: Validation = serde_json::from_str(&text).map_err(|_| PaymentError::BadResponse)?;
        if v.status == "INVALID_TRANSACTION" && text.contains("Store") {
            return Err(PaymentError::CredentialsRejected);
        }
        Ok(
            match (
                v.status.as_str(),
                v.tran_id,
                v.currency_type,
                v.currency_amount,
            ) {
                ("VALID" | "VALIDATED", Some(order_id), Some(currency), Some(amount)) => {
                    // "499.00" or "499.0000": keep two decimals.
                    let amount = match amount.split_once('.') {
                        Some((int, frac)) if frac.trim_end_matches('0').len() <= 2 => {
                            format!("{int}.{:0<2}", frac.trim_end_matches('0'))
                        }
                        Some(_) => return Ok(Verdict::NotPaid),
                        None => amount,
                    };
                    match money::to_minor(&amount) {
                        Some(minor) => Verdict::Paid {
                            reference: v.val_id.unwrap_or_else(|| val_id.to_owned()),
                            order_id,
                            minor,
                            currency: currency.to_ascii_uppercase(),
                        },
                        None => Verdict::NotPaid,
                    }
                }
                _ => Verdict::NotPaid,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_ids() {
        assert!(valid_store_id("testbox"));
        assert!(valid_store_id("dhabo6789abcd1234"));
        assert!(!valid_store_id("a b"));
        assert!(!valid_store_id("ab"));
    }
}
