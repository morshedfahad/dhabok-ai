//! AI model providers (roadmap step 4).
//!
//! Staff connect a provider in the Admin Portal (its endpoint and an API key
//! sealed with the master key) and turn its deployments into models. This
//! crate talks to the provider and records every call's tokens and provider
//! cost. Customer credits are separate (billing, step 5).
//!
//! Providers: Azure OpenAI, OpenAI and Anthropic. The request and response
//! types are the chat-completions shape; [`anthropic`] translates.

pub mod anthropic;
pub mod azure;
pub mod browser;
pub mod endpoint;
pub mod google;
pub mod mcp;
pub mod media;
pub mod realtime;
pub mod speech;
pub mod tools;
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
    /// A tool's answer to one of the model's calls.
    Tool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
    /// The model's calls to tools (assistant messages only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    /// The call this message answers (tool messages only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// Pictures for the model to look at (user messages only), as `data:`
    /// URLs; sent next to the text.
    #[serde(skip)]
    pub images: Vec<String>,
    /// The provider's own record of an assistant turn, sent back as is
    /// (Anthropic: its content blocks, thinking included).
    #[serde(skip)]
    pub raw: Option<serde_json::Value>,
}

impl Message {
    /// A plain message.
    #[must_use]
    pub fn new(role: Role, content: impl Into<String>) -> Self {
        Self {
            role,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            images: Vec::new(),
            raw: None,
        }
    }

    /// A person's message with pictures (`data:` URLs) to look at.
    #[must_use]
    pub fn with_images(content: impl Into<String>, images: Vec<String>) -> Self {
        Self {
            images,
            ..Self::new(Role::User, content)
        }
    }

    /// The model's turn that asked for tools.
    #[must_use]
    pub fn assistant_calls(content: impl Into<String>, calls: Vec<ToolCall>) -> Self {
        Self {
            role: Role::Assistant,
            content: content.into(),
            tool_calls: calls,
            tool_call_id: None,
            images: Vec::new(),
            raw: None,
        }
    }

    /// The model's turn that asked for tools, as the provider wrote it.
    #[must_use]
    pub fn from_reply(c: &Completion) -> Self {
        Self {
            raw: c.raw.clone(),
            ..Self::assistant_calls(c.text.clone(), c.tool_calls.clone())
        }
    }

    /// A tool's answer to call `id`.
    #[must_use]
    pub fn tool_result(id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: Role::Tool,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: Some(id.into()),
            images: Vec::new(),
            raw: None,
        }
    }
}

/// A tool the model may call: a function with JSON-schema parameters.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,
}

/// The model's call to a tool, in the provider's shape.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    #[serde(rename = "type", default = "function_kind")]
    pub kind: String,
    pub function: FunctionCall,
}

fn function_kind() -> String {
    "function".to_owned()
}

/// Which function, with its arguments as JSON text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionCall {
    pub name: String,
    #[serde(default)]
    pub arguments: String,
}

/// One request for a reply.
#[derive(Clone, Debug)]
pub struct ChatRequest {
    pub messages: Vec<Message>,
    /// Upper bound for the reply, including any reasoning tokens.
    pub max_output_tokens: u32,
    /// Tools the model may call (not when streaming).
    pub tools: Vec<ToolSpec>,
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
    /// Tools the model wants called before it answers.
    pub tool_calls: Vec<ToolCall>,
    /// The provider's own record of the turn, when it must be sent back as
    /// is (see [`Message::raw`]).
    pub raw: Option<serde_json::Value>,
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
