//! Payment providers (roadmap step 5, part B).
//!
//! Organizations buy credits through a provider's own payment page, so card
//! and wallet details never reach Dhabok. This crate does the provider side:
//! starting a checkout and checking, with the provider itself, that a
//! payment really happened. Orders and credits live in the database crates.
//!
//! Providers: Stripe (cards, international) and SSLCommerz (Bangladesh:
//! cards, bKash, Nagad, banks). Each has a sandbox for testing.

pub mod bkash;
pub mod money;
pub mod sslcommerz;
pub mod stripe;

use std::time::Duration;

pub use reqwest::Client as HttpClient;

/// Where the providers are. Production always uses [`Hosts::real`]; tests
/// point them at local fakes.
#[derive(Clone, Debug)]
pub struct Hosts {
    pub stripe: String,
    pub sslcommerz_sandbox: String,
    pub sslcommerz_live: String,
    pub bkash_sandbox: String,
    pub bkash_live: String,
}

impl Hosts {
    #[must_use]
    pub fn real() -> Self {
        Self {
            stripe: "https://api.stripe.com".to_owned(),
            sslcommerz_sandbox: "https://sandbox.sslcommerz.com".to_owned(),
            sslcommerz_live: "https://securepay.sslcommerz.com".to_owned(),
            bkash_sandbox: bkash::SANDBOX.to_owned(),
            bkash_live: bkash::LIVE.to_owned(),
        }
    }

    /// Every host at one local address (tests).
    #[must_use]
    pub fn local(base: &str) -> Self {
        Self {
            stripe: base.to_owned(),
            sslcommerz_sandbox: base.to_owned(),
            sslcommerz_live: base.to_owned(),
            bkash_sandbox: format!("{base}/bkash"),
            bkash_live: format!("{base}/bkash"),
        }
    }
}

/// The client providers are called with: no redirects, bounded time.
///
/// # Errors
/// When the TLS setup fails.
pub fn http_client() -> Result<reqwest::Client, reqwest::Error> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(30))
        .build()
}

/// Why a provider call failed. The codes are shown to staff and customers.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PaymentError {
    /// The provider couldn't be reached or answered with a server error.
    #[error("unavailable")]
    Unavailable,
    /// The provider refused our credentials.
    #[error("credentials_rejected")]
    CredentialsRejected,
    /// The provider refused the request; its reason, for the logs.
    #[error("rejected: {0}")]
    Rejected(String),
    /// The answer couldn't be read.
    #[error("bad_response")]
    BadResponse,
}

impl PaymentError {
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::CredentialsRejected => "credentials_rejected",
            Self::Rejected(_) => "rejected",
            Self::BadResponse => "bad_response",
        }
    }
}

/// A started checkout: where to send the customer, and the provider's id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checkout {
    pub redirect_url: String,
    pub reference: String,
}

/// What the provider says about a payment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Paid in full: the provider's reference, the amount (minor units) and
    /// currency (upper case) it confirms, and our order id it carries.
    Paid {
        reference: String,
        order_id: String,
        minor: i64,
        currency: String,
    },
    /// Not paid (yet, or ever).
    NotPaid,
}

/// The order a checkout is for.
#[derive(Clone, Debug)]
pub struct OrderRequest<'a> {
    pub order_id: &'a str,
    /// Minor units (cents, poisha).
    pub minor: i64,
    /// `USD` or `BDT`.
    pub currency: &'a str,
    /// What the customer sees, e.g. "1,000 credits".
    pub description: &'a str,
    pub customer_name: &'a str,
    pub customer_email: &'a str,
}
