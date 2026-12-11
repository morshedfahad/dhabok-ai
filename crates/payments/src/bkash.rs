//! bKash tokenized checkout (Bangladesh), for organizations' own shops with
//! their own merchant account.
//!
//! 1. [`Bkash::create`] gets a grant token and opens a payment; the buyer
//!    goes to `bkashURL`.
//! 2. bKash sends the buyer back to our callback with `paymentID` and
//!    `status`. That isn't trusted: [`Bkash::execute`] completes the
//!    payment with bKash, which answers with the amount and our invoice
//!    number (the order id).

use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Checkout, PaymentError, Verdict, money};

/// bKash's sandbox and live addresses.
pub const SANDBOX: &str = "https://tokenized.sandbox.bka.sh/v1.2.0-beta";
pub const LIVE: &str = "https://tokenized.pay.bka.sh/v1.2.0-beta";

/// A merchant's tokenized checkout credentials.
#[derive(Clone)]
pub struct Bkash {
    pub base: String,
    pub app_key: String,
    pub app_secret: String,
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for Bkash {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Bkash")
            .field("base", &self.base)
            .field("app_key", &self.app_key)
            .finish_non_exhaustive()
    }
}

/// The secret parts, kept sealed together as one text.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, Deserialize)]
pub struct Secrets {
    pub app_secret: String,
    pub username: String,
    pub password: String,
}

#[derive(Deserialize)]
struct Grant {
    #[serde(default)]
    id_token: Option<String>,
    #[serde(default, rename = "statusMessage")]
    status_message: Option<String>,
}

fn code_of(v: &Value) -> &str {
    v.get("statusCode")
        .or_else(|| v.get("errorCode"))
        .and_then(Value::as_str)
        .unwrap_or("")
}

async fn read(res: Result<reqwest::Response, reqwest::Error>) -> Result<Value, PaymentError> {
    let res = res.map_err(|_| PaymentError::Unavailable)?;
    if res.status().is_server_error() {
        return Err(PaymentError::Unavailable);
    }
    let text = res.text().await.map_err(|_| PaymentError::Unavailable)?;
    serde_json::from_str(&text).map_err(|_| PaymentError::BadResponse)
}

impl Bkash {
    async fn token(&self, http: &reqwest::Client) -> Result<String, PaymentError> {
        let v = read(
            http.post(format!("{}/tokenized/checkout/token/grant", self.base))
                .header("username", &self.username)
                .header("password", &self.password)
                .json(&json!({ "app_key": self.app_key, "app_secret": self.app_secret }))
                .send()
                .await,
        )
        .await?;
        let grant: Grant = serde_json::from_value(v).map_err(|_| PaymentError::BadResponse)?;
        match grant.id_token {
            Some(t) if !t.is_empty() => Ok(t),
            // bKash says why in `statusMessage`; a refused grant means the
            // credentials are wrong (or for the other environment).
            _ if grant.status_message.is_some() => Err(PaymentError::CredentialsRejected),
            _ => Err(PaymentError::BadResponse),
        }
    }

    async fn call(
        &self,
        http: &reqwest::Client,
        token: &str,
        path: &str,
        body: &Value,
    ) -> Result<Value, PaymentError> {
        read(
            http.post(format!("{}/tokenized/checkout/{path}", self.base))
                .header("authorization", token)
                .header("x-app-key", &self.app_key)
                .json(body)
                .send()
                .await,
        )
        .await
    }

    /// Opens a payment of `minor` poisha for our `order_id`; `callback` is
    /// where bKash sends the buyer back.
    ///
    /// # Errors
    /// [`PaymentError`].
    pub async fn create(
        &self,
        http: &reqwest::Client,
        order_id: &str,
        minor: i64,
        payer: &str,
        callback: &str,
    ) -> Result<Checkout, PaymentError> {
        let token = self.token(http).await?;
        let v = self
            .call(
                http,
                &token,
                "create",
                &json!({
                    "mode": "0011",
                    "payerReference": payer,
                    "callbackURL": callback,
                    "amount": money::from_minor(minor),
                    "currency": "BDT",
                    "intent": "sale",
                    "merchantInvoiceNumber": order_id,
                }),
            )
            .await?;
        let url = v.get("bkashURL").and_then(Value::as_str);
        let id = v.get("paymentID").and_then(Value::as_str);
        match (code_of(&v), url, id) {
            ("0000", Some(url), Some(id)) => Ok(Checkout {
                redirect_url: url.to_owned(),
                reference: id.to_owned(),
            }),
            (code, ..) => Err(PaymentError::Rejected(format!("bkash_{code}"))),
        }
    }

    /// Completes a payment the buyer approved, and says whether it was paid.
    ///
    /// # Errors
    /// [`PaymentError`].
    pub async fn execute(
        &self,
        http: &reqwest::Client,
        payment_id: &str,
    ) -> Result<Verdict, PaymentError> {
        if payment_id.is_empty()
            || payment_id.len() > 100
            || !payment_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Ok(Verdict::NotPaid);
        }
        let token = self.token(http).await?;
        let mut v = self
            .call(http, &token, "execute", &json!({ "paymentID": payment_id }))
            .await?;
        // Already executed (a repeated callback): ask for its state instead.
        if code_of(&v) == "2117" || code_of(&v) == "2062" {
            v = self
                .call(
                    http,
                    &token,
                    "payment/status",
                    &json!({ "paymentID": payment_id }),
                )
                .await?;
        }
        Ok(verdict(&v))
    }
}

fn verdict(v: &Value) -> Verdict {
    let completed = v.get("transactionStatus").and_then(Value::as_str) == Some("Completed");
    let order = v.get("merchantInvoiceNumber").and_then(Value::as_str);
    let trx = v.get("trxID").and_then(Value::as_str);
    let minor = v.get("amount").and_then(Value::as_str).and_then(|a| {
        // "120" or "120.00" or "120.5"
        let a = a.trim();
        let trimmed = match a.split_once('.') {
            Some((i, f)) if f.trim_end_matches('0').is_empty() => i.to_owned(),
            Some((i, f)) => format!("{i}.{}", f.trim_end_matches('0')),
            None => a.to_owned(),
        };
        money::to_minor(&trimmed)
    });
    match (completed, order, trx, minor) {
        (true, Some(order), Some(trx), Some(minor)) => Verdict::Paid {
            reference: trx.to_owned(),
            order_id: order.to_owned(),
            minor,
            currency: v
                .get("currency")
                .and_then(Value::as_str)
                .unwrap_or("BDT")
                .to_ascii_uppercase(),
        },
        _ => Verdict::NotPaid,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_execute_answers() {
        let paid = json!({ "statusCode": "0000", "transactionStatus": "Completed", "trxID": "T1",
                           "amount": "1250.50", "currency": "BDT", "merchantInvoiceNumber": "o1" });
        assert_eq!(
            verdict(&paid),
            Verdict::Paid {
                reference: "T1".into(),
                order_id: "o1".into(),
                minor: 125_050,
                currency: "BDT".into()
            }
        );
        let whole = json!({ "transactionStatus": "Completed", "trxID": "T", "amount": "120",
                            "merchantInvoiceNumber": "o" });
        assert!(matches!(
            verdict(&whole),
            Verdict::Paid { minor: 12_000, .. }
        ));
        let failed = json!({ "statusCode": "2056", "transactionStatus": "Initiated" });
        assert_eq!(verdict(&failed), Verdict::NotPaid);
    }
}
