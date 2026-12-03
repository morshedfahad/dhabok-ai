//! AI model providers (roadmap step 4).
//!
//! Staff connect a provider in the Admin Portal (its endpoint and an API key
//! sealed with the master key) and turn its deployments into models. This
//! crate talks to the provider and records every call's tokens and provider
//! cost. Customer credits are separate (billing, step 5).
//!
//! Providers: Azure OpenAI. The request and response types are the provider's
//! chat-completions shape, so other OpenAI-compatible providers can follow.

pub mod azure;
pub mod endpoint;
pub mod usage;

/// The HTTP client type providers are called with.
pub use reqwest::Client as HttpClient;

use serde::{Deserialize, Serialize};

/// Who wrote a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    /// Instructions from the agent's setup.
    System,
    User,
    Assistant,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
}

/// One request for a reply.
#[derive(Clone, Debug)]
pub struct ChatRequest {
    pub messages: Vec<Message>,
    /// Upper bound for the reply, including any reasoning tokens.
    pub max_output_tokens: u32,
}

/// Tokens the provider counted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TokenUsage {
    pub input_tokens: u32,
    pub output_tokens: u32,
}

/// A finished reply.
#[derive(Clone, Debug)]
pub struct Completion {
    pub text: String,
    pub usage: TokenUsage,
    /// Why the provider stopped, as it reported (`stop`, `length`, …).
    pub finish_reason: Option<String>,
}

/// Why a call failed. The codes are shown to staff and stored with usage.
#[derive(Debug, thiserror::Error)]
pub enum AiError {
    /// The provider refused the key.
    #[error("the provider refused the API key")]
    KeyRejected,
    /// The deployment (model) doesn't exist at this endpoint.
    #[error("deployment not found")]
    DeploymentNotFound,
    #[error("rate limited by the provider")]
    RateLimited,
    /// The provider refused the request (unsupported parameter, content
    /// filter, too long, …); `code` is the provider's own code if it gave one.
    #[error("the provider refused the request: {code}")]
    Rejected { code: String },
    /// Couldn't connect, timed out, or the provider failed.
    #[error("the provider can't be reached")]
    Unavailable,
    /// The answer wasn't in the expected shape.
    #[error("unexpected answer from the provider")]
    BadResponse,
}

impl AiError {
    /// A short, stable code for logs, usage records and the Admin Portal.
    #[must_use]
    pub fn code(&self) -> &str {
        match self {
            Self::KeyRejected => "key_rejected",
            Self::DeploymentNotFound => "deployment_not_found",
            Self::RateLimited => "rate_limited",
            Self::Rejected { .. } => "rejected",
            Self::Unavailable => "unavailable",
            Self::BadResponse => "bad_response",
        }
    }
}
