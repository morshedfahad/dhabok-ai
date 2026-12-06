//! Stripe Checkout.
//!
//! 1. [`Stripe::checkout`] creates a Checkout Session for one order and
//!    returns Stripe's payment page.
//! 2. The payment is confirmed either when the customer comes back
//!    ([`Stripe::session`], asking Stripe) or by a signed webhook event
//!    ([`verify_webhook`]). Both paths check the amount and currency.
//!
//! Keys starting `sk_test_` use Stripe's sandbox; `sk_live_` real money.

use hmac::{Hmac, KeyInit as _, Mac as _};
use serde::Deserialize;
use sha2::Sha256;
use subtle::ConstantTimeEq as _;

use crate::{Checkout, OrderRequest, PaymentError, Verdict};

/// How old a webhook signature may be (seconds).
pub const WEBHOOK_TOLERANCE: i64 = 300;

/// Whether a secret key is for the sandbox (`Some(true)`), real money
/// (`Some(false)`), or not a Stripe secret key.
#[must_use]
pub fn key_mode(key: &str) -> Option<bool> {
    let ok = key.len() <= 255 && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if !ok {
        return None;
    }
    if key.starts_with("sk_test_") || key.starts_with("rk_test_") {
        Some(true)
    } else if key.starts_with("sk_live_") || key.starts_with("rk_live_") {
        Some(false)
    } else {
        None
    }
}

/// A Stripe account, by its secret key.
#[derive(Clone)]
pub struct Stripe {
    pub base: String,
    pub secret_key: String,
}

impl std::fmt::Debug for Stripe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stripe")
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
struct Session {
    id: String,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    payment_status: Option<String>,
    #[serde(default)]
    amount_total: Option<i64>,
    #[serde(default)]
    currency: Option<String>,
    #[serde(default)]
    client_reference_id: Option<String>,
}

impl Session {
    fn verdict(self) -> Verdict {
        match (
            self.payment_status.as_deref(),
            self.amount_total,
            self.currency,
            self.client_reference_id,
        ) {
            (Some("paid"), Some(minor), Some(currency), Some(order_id)) => Verdict::Paid {
                reference: self.id,
                order_id,
                minor,
                currency: currency.to_ascii_uppercase(),
            },
            _ => Verdict::NotPaid,
        }
    }
}

async fn read<T: for<'de> Deserialize<'de>>(res: reqwest::Response) -> Result<T, PaymentError> {
    let status = res.status();
    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Err(PaymentError::CredentialsRejected);
    }
    if status.is_server_error() || status.as_u16() == 429 {
        return Err(PaymentError::Unavailable);
    }
    let body = res.text().await.map_err(|_| PaymentError::Unavailable)?;
    if !status.is_success() {
        let reason = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v["error"]["message"].as_str().map(str::to_owned))
            .unwrap_or_else(|| status.to_string());
        return Err(PaymentError::Rejected(reason));
    }
    serde_json::from_str(&body).map_err(|_| PaymentError::BadResponse)
}

impl Stripe {
    /// Starts a checkout. `success_url` may contain `{CHECKOUT_SESSION_ID}`,
    /// which Stripe fills in.
    ///
    /// # Errors
    /// [`PaymentError`].
    pub async fn checkout(
        &self,
        http: &reqwest::Client,
        order: &OrderRequest<'_>,
        success_url: &str,
        cancel_url: &str,
    ) -> Result<Checkout, PaymentError> {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("mode", "payment")
            .append_pair("success_url", success_url)
            .append_pair("cancel_url", cancel_url)
            .append_pair("client_reference_id", order.order_id)
            .append_pair("customer_email", order.customer_email)
            .append_pair("metadata[order_id]", order.order_id)
            .append_pair("line_items[0][quantity]", "1")
            .append_pair(
                "line_items[0][price_data][currency]",
                &order.currency.to_ascii_lowercase(),
            )
            .append_pair(
                "line_items[0][price_data][unit_amount]",
                &order.minor.to_string(),
            )
            .append_pair(
                "line_items[0][price_data][product_data][name]",
                order.description,
            )
            .finish();
        let res = http
            .post(format!("{}/v1/checkout/sessions", self.base))
            .bearer_auth(&self.secret_key)
            .header("content-type", "application/x-www-form-urlencoded")
            // Retrying the same order never makes a second session.
            .header("idempotency-key", format!("checkout-{}", order.order_id))
            .body(body)
            .send()
            .await
            .map_err(|_| PaymentError::Unavailable)?;
        let session: Session = read(res).await?;
        let redirect_url = session.url.ok_or(PaymentError::BadResponse)?;
        if !redirect_url.starts_with("https://") && !self.base.starts_with("http://127.0.0.1") {
            return Err(PaymentError::BadResponse);
        }
        Ok(Checkout {
            redirect_url,
            reference: session.id,
        })
    }

    /// Asks Stripe about a checkout session.
    ///
    /// # Errors
    /// [`PaymentError`].
    pub async fn session(
        &self,
        http: &reqwest::Client,
        session_id: &str,
    ) -> Result<Verdict, PaymentError> {
        if !session_id.starts_with("cs_")
            || session_id.len() > 255
            || !session_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return Ok(Verdict::NotPaid);
        }
        let res = http
            .get(format!("{}/v1/checkout/sessions/{session_id}", self.base))
            .bearer_auth(&self.secret_key)
            .send()
            .await
            .map_err(|_| PaymentError::Unavailable)?;
        Ok(read::<Session>(res).await?.verdict())
    }
}

#[derive(Deserialize)]
struct Event {
    #[serde(rename = "type")]
    kind: String,
    data: EventData,
}

#[derive(Deserialize)]
struct EventData {
    object: Session,
}

/// Why a webhook was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebhookError {
    /// Missing, malformed, wrong or too old signature.
    BadSignature,
    /// Signed, but not something we read.
    BadPayload,
}

/// Checks a webhook's `Stripe-Signature` header against the raw body and
/// the endpoint's signing secret (`whsec_…`), then reads it. Returns the
/// verdict for checkout events and `NotPaid` for every other event.
///
/// # Errors
/// [`WebhookError`].
pub fn verify_webhook(
    body: &[u8],
    signature_header: &str,
    secret: &str,
    now: i64,
) -> Result<Verdict, WebhookError> {
    let mut timestamp = None;
    let mut signatures = Vec::new();
    for part in signature_header.split(',') {
        match part.trim().split_once('=') {
            Some(("t", v)) => timestamp = v.parse::<i64>().ok(),
            Some(("v1", v)) => signatures.push(v),
            _ => {}
        }
    }
    let t = timestamp.ok_or(WebhookError::BadSignature)?;
    if (now - t).abs() > WEBHOOK_TOLERANCE {
        return Err(WebhookError::BadSignature);
    }
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes())
        .map_err(|_| WebhookError::BadSignature)?;
    mac.update(t.to_string().as_bytes());
    mac.update(b".");
    mac.update(body);
    let expected = hex::encode(mac.finalize().into_bytes());
    let valid = signatures
        .iter()
        .any(|s| bool::from(expected.as_bytes().ct_eq(s.as_bytes())));
    if !valid {
        return Err(WebhookError::BadSignature);
    }
    let event: Event = serde_json::from_slice(body).map_err(|_| WebhookError::BadPayload)?;
    Ok(match event.kind.as_str() {
        "checkout.session.completed" | "checkout.session.async_payment_succeeded" => {
            event.data.object.verdict()
        }
        _ => Verdict::NotPaid,
    })
}

/// A `Stripe-Signature` header for `body` (tests and fakes).
#[must_use]
pub fn sign_webhook(body: &[u8], secret: &str, t: i64) -> String {
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret.as_bytes()) else {
        return String::new();
    };
    mac.update(t.to_string().as_bytes());
    mac.update(b".");
    mac.update(body);
    format!("t={t},v1={}", hex::encode(mac.finalize().into_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_modes() {
        assert_eq!(key_mode("sk_test_abc123"), Some(true));
        assert_eq!(key_mode("sk_live_abc123"), Some(false));
        assert_eq!(key_mode("pk_test_abc"), None);
        assert_eq!(key_mode("sk_test_a b"), None);
    }

    fn event(kind: &str, status: &str) -> Vec<u8> {
        serde_json::json!({
            "type": kind,
            "data": { "object": {
                "id": "cs_test_1", "payment_status": status, "amount_total": 49_900,
                "currency": "bdt", "client_reference_id": "order-1"
            } }
        })
        .to_string()
        .into_bytes()
    }

    #[test]
    fn webhooks_need_a_fresh_valid_signature() {
        let body = event("checkout.session.completed", "paid");
        let header = sign_webhook(&body, "whsec_x", 1_000);
        assert_eq!(
            verify_webhook(&body, &header, "whsec_x", 1_100),
            Ok(Verdict::Paid {
                reference: "cs_test_1".into(),
                order_id: "order-1".into(),
                minor: 49_900,
                currency: "BDT".into(),
            })
        );
        assert_eq!(
            verify_webhook(&body, &header, "whsec_other", 1_100),
            Err(WebhookError::BadSignature)
        );
        assert_eq!(
            verify_webhook(&body, &header, "whsec_x", 1_000 + WEBHOOK_TOLERANCE + 1),
            Err(WebhookError::BadSignature)
        );
        let mut tampered = body.clone();
        tampered[10] ^= 1;
        assert_eq!(
            verify_webhook(&tampered, &header, "whsec_x", 1_100),
            Err(WebhookError::BadSignature)
        );
        assert_eq!(
            verify_webhook(&body, "v1=abc", "whsec_x", 1_100),
            Err(WebhookError::BadSignature)
        );
    }

    #[test]
    fn only_paid_checkouts_count() {
        let unpaid = event("checkout.session.completed", "unpaid");
        let header = sign_webhook(&unpaid, "s", 5);
        assert_eq!(
            verify_webhook(&unpaid, &header, "s", 5),
            Ok(Verdict::NotPaid)
        );
        let other = event("charge.refunded", "paid");
        let header = sign_webhook(&other, "s", 5);
        assert_eq!(
            verify_webhook(&other, &header, "s", 5),
            Ok(Verdict::NotPaid)
        );
    }
}
