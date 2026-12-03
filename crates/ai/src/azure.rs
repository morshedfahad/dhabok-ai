//! Azure OpenAI chat completions.
//!
//! Two address styles:
//! - no API version: the v1 API, `POST {endpoint}/openai/v1/chat/completions`
//!   with the deployment name as `model`;
//! - with an API version (like `2025-04-01-preview`):
//!   `POST {endpoint}/openai/deployments/{deployment}/chat/completions?api-version=…`.
//!
//! The key goes in the `api-key` header. `max_completion_tokens` is used, which
//! reasoning models (such as gpt-5-mini) need; `temperature` is not sent, as
//! those models don't accept it.

use std::time::Duration;

use serde::Deserialize;
use serde_json::json;

use crate::{AiError, ChatRequest, Completion, TokenUsage};

/// A provider connection: endpoint (already checked), key and API version.
#[derive(Clone)]
pub struct AzureOpenAi {
    pub endpoint: String,
    pub api_key: String,
    pub api_version: Option<String>,
}

impl std::fmt::Debug for AzureOpenAi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AzureOpenAi")
            .field("endpoint", &self.endpoint)
            .field("api_version", &self.api_version)
            .finish_non_exhaustive()
    }
}

/// The shared HTTP client for providers: no redirects (the key must not
/// follow one), bounded time.
///
/// # Errors
/// When the TLS setup fails.
pub fn http_client(timeout: Duration) -> Result<reqwest::Client, reqwest::Error> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(timeout)
        .build()
}

#[derive(Deserialize)]
struct ApiUsage {
    #[serde(default)]
    prompt_tokens: u32,
    #[serde(default)]
    completion_tokens: u32,
}

#[derive(Deserialize)]
struct ApiMessage {
    #[serde(default)]
    content: Option<String>,
}

#[derive(Deserialize)]
struct ApiChoice {
    message: ApiMessage,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct ApiResponse {
    choices: Vec<ApiChoice>,
    #[serde(default)]
    usage: Option<ApiUsage>,
}

#[derive(Deserialize)]
struct ApiErrorBody {
    error: Option<ApiErrorDetail>,
}

#[derive(Deserialize)]
struct ApiErrorDetail {
    #[serde(default)]
    code: Option<String>,
}

impl AzureOpenAi {
    /// The request address for a deployment.
    #[must_use]
    pub fn url(&self, deployment: &str) -> String {
        match &self.api_version {
            None => format!("{}/openai/v1/chat/completions", self.endpoint),
            Some(v) => format!(
                "{}/openai/deployments/{deployment}/chat/completions?api-version={v}",
                self.endpoint
            ),
        }
    }

    fn body(&self, deployment: &str, req: &ChatRequest) -> serde_json::Value {
        let mut body = json!({
            "messages": req.messages,
            "max_completion_tokens": req.max_output_tokens,
        });
        if self.api_version.is_none() {
            body["model"] = json!(deployment);
        }
        body
    }

    /// Asks for a whole reply.
    ///
    /// # Errors
    /// See [`AiError`].
    pub async fn complete(
        &self,
        http: &reqwest::Client,
        deployment: &str,
        req: &ChatRequest,
    ) -> Result<Completion, AiError> {
        let res = http
            .post(self.url(deployment))
            .header("api-key", &self.api_key)
            .json(&self.body(deployment, req))
            .send()
            .await
            .map_err(|e| {
                tracing::warn!(error = %e, "AI provider request failed");
                AiError::Unavailable
            })?;
        let status = res.status();
        if !status.is_success() {
            let code = res
                .json::<ApiErrorBody>()
                .await
                .ok()
                .and_then(|b| b.error)
                .and_then(|e| e.code);
            return Err(error_for(status.as_u16(), code));
        }
        let body: ApiResponse = res.json().await.map_err(|_| AiError::BadResponse)?;
        let choice = body
            .choices
            .into_iter()
            .next()
            .ok_or(AiError::BadResponse)?;
        let usage = body.usage.map_or_else(TokenUsage::default, |u| TokenUsage {
            input_tokens: u.prompt_tokens,
            output_tokens: u.completion_tokens,
        });
        Ok(Completion {
            text: choice.message.content.unwrap_or_default(),
            usage,
            finish_reason: choice.finish_reason,
        })
    }
}

/// Maps a provider status (and its error code) to an [`AiError`].
#[must_use]
pub fn error_for(status: u16, code: Option<String>) -> AiError {
    match status {
        401 | 403 => AiError::KeyRejected,
        404 => AiError::DeploymentNotFound,
        429 => AiError::RateLimited,
        400 | 413 | 422 => AiError::Rejected {
            // Keep only a short, plain code from the provider.
            code: code
                .filter(|c| {
                    c.len() <= 64
                        && c.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                })
                .unwrap_or_else(|| "bad_request".to_owned()),
        },
        _ => AiError::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Message, Role};

    fn client(version: Option<&str>) -> AzureOpenAi {
        AzureOpenAi {
            endpoint: "https://acme.openai.azure.com".into(),
            api_key: "secret".into(),
            api_version: version.map(Into::into),
        }
    }

    #[test]
    fn builds_both_address_styles() {
        assert_eq!(
            client(None).url("gpt-5-mini"),
            "https://acme.openai.azure.com/openai/v1/chat/completions"
        );
        assert_eq!(
            client(Some("2025-04-01-preview")).url("gpt-5-mini"),
            "https://acme.openai.azure.com/openai/deployments/gpt-5-mini/chat/completions?api-version=2025-04-01-preview"
        );
    }

    #[test]
    fn body_uses_completion_tokens_and_no_temperature() {
        let req = ChatRequest {
            messages: vec![Message {
                role: Role::User,
                content: "Hi".into(),
            }],
            max_output_tokens: 300,
        };
        let v1 = client(None).body("gpt-5-mini", &req);
        assert_eq!(v1["model"], "gpt-5-mini");
        assert_eq!(v1["max_completion_tokens"], 300);
        assert_eq!(v1["messages"][0]["role"], "user");
        assert!(v1.get("temperature").is_none());
        assert!(
            client(Some("2025-04-01-preview"))
                .body("gpt-5-mini", &req)
                .get("model")
                .is_none()
        );
    }

    #[test]
    fn maps_provider_errors() {
        assert!(matches!(error_for(401, None), AiError::KeyRejected));
        assert!(matches!(error_for(404, None), AiError::DeploymentNotFound));
        assert!(matches!(error_for(429, None), AiError::RateLimited));
        assert!(matches!(error_for(503, None), AiError::Unavailable));
        assert!(matches!(
            error_for(400, Some("unsupported_parameter".into())),
            AiError::Rejected { code } if code == "unsupported_parameter"
        ));
        assert!(matches!(
            error_for(400, Some("<script>".into())),
            AiError::Rejected { code } if code == "bad_request"
        ));
    }

    #[test]
    fn debug_never_shows_the_key() {
        assert!(!format!("{:?}", client(None)).contains("secret"));
    }
}
