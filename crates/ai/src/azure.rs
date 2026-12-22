//! Azure OpenAI chat completions.
//!
//! Replies come whole ([`AzureOpenAi::complete`]) or streamed piece by piece
//! as server-sent events ([`AzureOpenAi::stream`]).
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

use futures_util::StreamExt as _;
use serde::Deserialize;
use serde_json::json;

use crate::{AiError, ChatRequest, Completion, TokenUsage};

/// Which API a connection speaks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Flavor {
    /// Azure OpenAI (`api-key` header, Azure paths).
    #[default]
    Azure,
    /// OpenAI itself: `{endpoint}/v1/…`, `Authorization: Bearer`.
    OpenAi,
    /// Anthropic's Messages API (see [`crate::anthropic`]).
    Anthropic,
}

impl Flavor {
    /// The flavor for a provider kind (`azure_openai`, `openai`, `anthropic`).
    #[must_use]
    pub fn of(kind: &str) -> Self {
        match kind {
            "openai" => Self::OpenAi,
            "anthropic" => Self::Anthropic,
            _ => Self::Azure,
        }
    }
}

/// A provider connection: endpoint (already checked), key and API version.
#[derive(Clone)]
pub struct AzureOpenAi {
    pub endpoint: String,
    pub api_key: String,
    pub api_version: Option<String>,
    pub flavor: Flavor,
}

impl std::fmt::Debug for AzureOpenAi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AzureOpenAi")
            .field("endpoint", &self.endpoint)
            .field("api_version", &self.api_version)
            .field("flavor", &self.flavor)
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
    #[serde(default)]
    tool_calls: Vec<crate::ToolCall>,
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
    /// The header the key goes in, and its value.
    fn auth(&self) -> (&'static str, String) {
        match self.flavor {
            Flavor::OpenAi => ("authorization", format!("Bearer {}", self.api_key)),
            _ => ("api-key", self.api_key.clone()),
        }
    }

    /// The request address for a deployment.
    #[must_use]
    pub fn url(&self, deployment: &str) -> String {
        if self.flavor != Flavor::Azure {
            return format!("{}/v1/chat/completions", self.endpoint);
        }
        match &self.api_version {
            None => format!("{}/openai/v1/chat/completions", self.endpoint),
            Some(v) => format!(
                "{}/openai/deployments/{deployment}/chat/completions?api-version={v}",
                self.endpoint
            ),
        }
    }

    fn body(&self, deployment: &str, req: &ChatRequest) -> serde_json::Value {
        let messages: Vec<serde_json::Value> =
            req.messages
                .iter()
                .map(|m| {
                    let mut v = json!(m);
                    if !m.images.is_empty() {
                        let mut parts = vec![json!({ "type": "text", "text": m.content })];
                        parts.extend(m.images.iter().map(
                            |url| json!({ "type": "image_url", "image_url": { "url": url } }),
                        ));
                        v["content"] = json!(parts);
                    }
                    v
                })
                .collect();
        let mut body = json!({
            "messages": messages,
            "max_completion_tokens": req.max_output_tokens,
        });
        if self.api_version.is_none() || self.flavor != Flavor::Azure {
            body["model"] = json!(deployment);
        }
        if !req.tools.is_empty() {
            body["tools"] = req
                .tools
                .iter()
                .map(|t| json!({ "type": "function", "function": t }))
                .collect();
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
        if self.flavor == Flavor::Anthropic {
            return crate::anthropic::complete(self, http, deployment, req).await;
        }
        let res = http
            .post(self.url(deployment))
            .header(self.auth().0, self.auth().1)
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
            tool_calls: choice.message.tool_calls,
            raw: None,
        })
    }
}

#[derive(Deserialize)]
struct StreamDelta {
    #[serde(default)]
    content: Option<String>,
}

#[derive(Deserialize)]
struct StreamChoice {
    #[serde(default)]
    delta: Option<StreamDelta>,
    #[serde(default)]
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct StreamChunk {
    #[serde(default)]
    choices: Vec<StreamChoice>,
    #[serde(default)]
    usage: Option<ApiUsage>,
}

/// Reads server-sent events from the provider, a line at a time. Text pieces
/// go to `on_text`; the usage (sent last) and the stop reason are collected.
#[derive(Default)]
struct StreamReader {
    buffer: Vec<u8>,
    text: String,
    usage: TokenUsage,
    finish_reason: Option<String>,
    done: bool,
}

impl StreamReader {
    /// Longest line kept while waiting for its end (a chunk is far smaller).
    const MAX_LINE: usize = 1 << 20;

    fn feed(&mut self, bytes: &[u8], on_text: &mut impl FnMut(&str)) -> Result<(), AiError> {
        self.buffer.extend_from_slice(bytes);
        while let Some(end) = self.buffer.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.buffer.drain(..=end).collect();
            self.line(&line, on_text)?;
        }
        if self.buffer.len() > Self::MAX_LINE {
            return Err(AiError::BadResponse);
        }
        Ok(())
    }

    fn line(&mut self, raw: &[u8], on_text: &mut impl FnMut(&str)) -> Result<(), AiError> {
        let line = std::str::from_utf8(raw)
            .map_err(|_| AiError::BadResponse)?
            .trim_end_matches(['\r', '\n']);
        let Some(data) = line.strip_prefix("data:") else {
            return Ok(()); // blank lines, comments, other fields
        };
        let data = data.trim_start();
        if data == "[DONE]" {
            self.done = true;
            return Ok(());
        }
        let chunk: StreamChunk = serde_json::from_str(data).map_err(|_| AiError::BadResponse)?;
        if let Some(u) = chunk.usage {
            self.usage = TokenUsage {
                input_tokens: u.prompt_tokens,
                output_tokens: u.completion_tokens,
            };
        }
        for choice in chunk.choices {
            if let Some(text) = choice
                .delta
                .and_then(|d| d.content)
                .filter(|t| !t.is_empty())
            {
                self.text.push_str(&text);
                on_text(&text);
            }
            if choice.finish_reason.is_some() {
                self.finish_reason = choice.finish_reason;
            }
        }
        Ok(())
    }
}

impl AzureOpenAi {
    /// Asks for a reply streamed piece by piece. Each piece of text is passed
    /// to `on_text` as it arrives; the whole reply and its token usage are
    /// returned at the end.
    ///
    /// # Errors
    /// See [`AiError`]. A stream that breaks off is `Unavailable`.
    pub async fn stream(
        &self,
        http: &reqwest::Client,
        deployment: &str,
        req: &ChatRequest,
        mut on_text: impl FnMut(&str),
    ) -> Result<Completion, AiError> {
        if self.flavor == Flavor::Anthropic {
            return crate::anthropic::stream(self, http, deployment, req, on_text).await;
        }
        let mut body = self.body(deployment, req);
        body["stream"] = json!(true);
        body["stream_options"] = json!({ "include_usage": true });
        let res = http
            .post(self.url(deployment))
            .header(self.auth().0, self.auth().1)
            .json(&body)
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
        let mut reader = StreamReader::default();
        let mut bytes = res.bytes_stream();
        while let Some(piece) = bytes.next().await {
            let piece = piece.map_err(|e| {
                tracing::warn!(error = %e, "AI provider stream broke off");
                AiError::Unavailable
            })?;
            reader.feed(&piece, &mut on_text)?;
            if reader.done {
                break;
            }
        }
        if !reader.done && reader.finish_reason.is_none() {
            return Err(AiError::Unavailable);
        }
        Ok(Completion {
            text: reader.text,
            usage: reader.usage,
            finish_reason: reader.finish_reason,
            tool_calls: Vec::new(),
            raw: None,
        })
    }
}

/// How many numbers each embedding has. Fixed, so every vector fits the
/// same database column; models that make longer ones are asked to shorten
/// them (`dimensions`).
pub const EMBEDDING_DIMENSIONS: usize = 1536;

/// Most texts sent in one embeddings request.
pub const EMBEDDING_BATCH: usize = 32;

/// Vectors for some texts, in the same order, and the tokens they took.
#[derive(Clone, Debug)]
pub struct Embeddings {
    pub vectors: Vec<Vec<f32>>,
    pub input_tokens: u32,
}

#[derive(Deserialize)]
struct EmbeddingItem {
    embedding: Vec<f32>,
    #[serde(default)]
    index: usize,
}

#[derive(Deserialize)]
struct EmbeddingResponse {
    data: Vec<EmbeddingItem>,
    #[serde(default)]
    usage: Option<ApiUsage>,
}

impl AzureOpenAi {
    /// The embeddings address for a deployment.
    #[must_use]
    pub fn embeddings_url(&self, deployment: &str) -> String {
        if self.flavor != Flavor::Azure {
            return format!("{}/v1/embeddings", self.endpoint);
        }
        match &self.api_version {
            None => format!("{}/openai/v1/embeddings", self.endpoint),
            Some(v) => format!(
                "{}/openai/deployments/{deployment}/embeddings?api-version={v}",
                self.endpoint
            ),
        }
    }

    async fn embed_once(
        &self,
        http: &reqwest::Client,
        deployment: &str,
        texts: &[String],
        ask_dimensions: bool,
    ) -> Result<Embeddings, AiError> {
        let mut body = json!({ "input": texts });
        if ask_dimensions {
            body["dimensions"] = json!(EMBEDDING_DIMENSIONS);
        }
        if self.api_version.is_none() || self.flavor != Flavor::Azure {
            body["model"] = json!(deployment);
        }
        let res = http
            .post(self.embeddings_url(deployment))
            .header(self.auth().0, self.auth().1)
            .json(&body)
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
        let mut body: EmbeddingResponse = res.json().await.map_err(|_| AiError::BadResponse)?;
        body.data.sort_by_key(|d| d.index);
        if body.data.len() != texts.len() {
            return Err(AiError::BadResponse);
        }
        let vectors: Vec<Vec<f32>> = body.data.into_iter().map(|d| d.embedding).collect();
        if vectors
            .iter()
            .any(|v| v.len() != EMBEDDING_DIMENSIONS || v.iter().any(|x| !x.is_finite()))
        {
            return Err(AiError::Rejected {
                code: "wrong_dimensions".to_owned(),
            });
        }
        Ok(Embeddings {
            vectors,
            input_tokens: body.usage.map_or(0, |u| u.prompt_tokens),
        })
    }

    /// Turns texts (at most [`EMBEDDING_BATCH`]) into vectors of
    /// [`EMBEDDING_DIMENSIONS`] numbers. Newer models are asked for that
    /// size; older ones that refuse the request (but make that size anyway,
    /// like `text-embedding-ada-002`) are asked again without it.
    ///
    /// # Errors
    /// See [`AiError`]; `Rejected { code: "wrong_dimensions" }` when the
    /// model makes vectors of another size.
    pub async fn embed(
        &self,
        http: &reqwest::Client,
        deployment: &str,
        texts: &[String],
    ) -> Result<Embeddings, AiError> {
        if texts.is_empty() || texts.len() > EMBEDDING_BATCH {
            return Err(AiError::Rejected {
                code: "bad_batch".to_owned(),
            });
        }
        match self.embed_once(http, deployment, texts, true).await {
            Err(AiError::Rejected { code }) if code != "wrong_dimensions" => {
                self.embed_once(http, deployment, texts, false).await
            }
            other => other,
        }
    }
}

/// A vector as pgvector reads it: `[0.1,0.2,…]`.
#[must_use]
pub fn vector_text(v: &[f32]) -> String {
    let mut out = String::with_capacity(v.len() * 10 + 2);
    out.push('[');
    for (i, x) in v.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&x.to_string());
    }
    out.push(']');
    out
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
            flavor: Flavor::default(),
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
        let mut req = ChatRequest {
            messages: vec![Message::new(Role::User, "Hi")],
            max_output_tokens: 300,
            tools: Vec::new(),
        };
        let v1 = client(None).body("gpt-5-mini", &req);
        assert!(v1.get("tools").is_none());
        assert!(v1["messages"][0].get("tool_calls").is_none());
        req.tools.push(crate::ToolSpec {
            name: "weather".into(),
            description: "Today's weather".into(),
            parameters: json!({ "type": "object", "properties": {} }),
        });
        req.messages.push(Message::tool_result("call_1", "sunny"));
        let with_tools = client(None).body("gpt-5-mini", &req);
        assert_eq!(with_tools["tools"][0]["type"], "function");
        assert_eq!(with_tools["tools"][0]["function"]["name"], "weather");
        assert_eq!(with_tools["messages"][1]["role"], "tool");
        assert_eq!(with_tools["messages"][1]["tool_call_id"], "call_1");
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
    fn reads_streamed_pieces_split_anywhere() {
        let events = concat!(
            ": keep-alive\n\n",
            "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":\"\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\r\n\r\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"lo শুভ\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
            "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":5}}\n\n",
            "data: [DONE]\n\n",
        )
        .as_bytes();
        // Split into 7-byte pieces, cutting through lines and a Bangla letter.
        let mut reader = StreamReader::default();
        let mut seen = Vec::new();
        for piece in events.chunks(7) {
            reader
                .feed(piece, &mut |t| seen.push(t.to_owned()))
                .unwrap_or_else(|e| panic!("{e}"));
        }
        assert!(reader.done);
        assert_eq!(seen, ["Hel", "lo শুভ"]);
        assert_eq!(reader.text, "Hello শুভ");
        assert_eq!(reader.finish_reason.as_deref(), Some("stop"));
        assert_eq!(reader.usage.input_tokens, 12);
        assert_eq!(reader.usage.output_tokens, 5);
    }

    #[test]
    fn refuses_garbage_and_endless_lines() {
        let mut reader = StreamReader::default();
        assert!(reader.feed(b"data: {not json}\n", &mut |_| {}).is_err());
        let mut reader = StreamReader::default();
        let long = vec![b'a'; StreamReader::MAX_LINE + 1];
        assert!(reader.feed(&long, &mut |_| {}).is_err());
    }

    #[test]
    fn embeddings_addresses_and_vector_text() {
        assert_eq!(
            client(None).embeddings_url("emb"),
            "https://acme.openai.azure.com/openai/v1/embeddings"
        );
        assert_eq!(
            client(Some("2024-10-21")).embeddings_url("emb"),
            "https://acme.openai.azure.com/openai/deployments/emb/embeddings?api-version=2024-10-21"
        );
        assert_eq!(vector_text(&[0.5, -1.0, 0.25]), "[0.5,-1,0.25]");
    }

    #[test]
    fn debug_never_shows_the_key() {
        assert!(!format!("{:?}", client(None)).contains("secret"));
    }
}
