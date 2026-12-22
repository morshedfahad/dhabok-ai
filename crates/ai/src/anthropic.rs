//! Anthropic (Claude) chat, through the Messages API.
//!
//! The rest of the crate speaks the chat-completions shape; this module turns
//! a [`ChatRequest`] into a Messages request and the answer back into a
//! [`Completion`]:
//! - system messages go in the top-level `system` field;
//! - a user message's pictures (`data:` URLs) become `image` blocks;
//! - the model's tool calls are `tool_use` blocks, and tool answers are
//!   `tool_result` blocks in the next user turn (all answers of one turn in
//!   one message);
//! - an assistant turn that asked for tools is sent back exactly as the model
//!   wrote it (its thinking blocks included), from [`Completion::raw`].
//!
//! `POST {endpoint}/v1/messages`, key in `x-api-key`.

use futures_util::StreamExt as _;
use serde_json::{Value, json};

use crate::azure::{AzureOpenAi, error_for};
use crate::{AiError, ChatRequest, Completion, Message, Role, TokenUsage, ToolCall};

/// The API version header sent with every request.
pub const API_VERSION: &str = "2023-06-01";

/// The default endpoint.
pub const ENDPOINT: &str = "https://api.anthropic.com";

fn image_block(url: &str) -> Option<Value> {
    let rest = url.strip_prefix("data:")?;
    let (media_type, data) = rest.split_once(";base64,")?;
    Some(
        json!({ "type": "image", "source": { "type": "base64", "media_type": media_type, "data": data } }),
    )
}

fn assistant_blocks(m: &Message) -> Value {
    if let Some(raw) = &m.raw {
        return raw.clone();
    }
    let mut blocks = Vec::new();
    if !m.content.trim().is_empty() {
        blocks.push(json!({ "type": "text", "text": m.content }));
    }
    for call in &m.tool_calls {
        let input: Value = serde_json::from_str(&call.function.arguments)
            .ok()
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        blocks.push(json!({ "type": "tool_use", "id": call.id, "name": call.function.name, "input": input }));
    }
    json!(blocks)
}

/// The Messages request body.
#[must_use]
pub fn body(model: &str, req: &ChatRequest) -> Value {
    let mut system = Vec::new();
    let mut messages: Vec<Value> = Vec::new();
    for m in &req.messages {
        match m.role {
            Role::System => system.push(m.content.clone()),
            Role::User => {
                let mut blocks: Vec<Value> =
                    m.images.iter().filter_map(|u| image_block(u)).collect();
                blocks.push(json!({ "type": "text", "text": if m.content.is_empty() { " " } else { &m.content } }));
                messages.push(json!({ "role": "user", "content": blocks }));
            }
            Role::Assistant => {
                let blocks = assistant_blocks(m);
                if blocks.as_array().is_some_and(|b| !b.is_empty()) {
                    messages.push(json!({ "role": "assistant", "content": blocks }));
                }
            }
            Role::Tool => {
                let block = json!({
                    "type": "tool_result",
                    "tool_use_id": m.tool_call_id.clone().unwrap_or_default(),
                    "content": m.content,
                });
                // All answers to one turn's calls go in one user message.
                let joined = messages.last_mut().is_some_and(|last| {
                    let results = last["role"] == "user"
                        && last["content"]
                            .as_array()
                            .is_some_and(|c| c.iter().all(|b| b["type"] == "tool_result"));
                    if results && let Some(c) = last["content"].as_array_mut() {
                        c.push(block.clone());
                    }
                    results
                });
                if !joined {
                    messages.push(json!({ "role": "user", "content": [block] }));
                }
            }
        }
    }
    let mut body = json!({
        "model": model,
        "max_tokens": req.max_output_tokens,
        "messages": messages,
    });
    if !system.is_empty() {
        body["system"] = json!(system.join("\n\n"));
    }
    if !req.tools.is_empty() {
        body["tools"] = req
            .tools
            .iter()
            .map(|t| json!({ "name": t.name, "description": t.description, "input_schema": t.parameters }))
            .collect();
    }
    body
}

/// The stop reason in the chat-completions words the rest of the app knows.
fn finish(stop: &str) -> String {
    match stop {
        "end_turn" | "stop_sequence" => "stop",
        "max_tokens" => "length",
        "tool_use" => "tool_calls",
        "refusal" => "content_filter",
        other => other,
    }
    .to_owned()
}

/// A whole answer turned into a [`Completion`].
///
/// # Errors
/// `BadResponse` when it isn't a Messages answer.
pub fn completion(answer: Value) -> Result<Completion, AiError> {
    let content = answer["content"].as_array().ok_or(AiError::BadResponse)?;
    let mut text = String::new();
    let mut tool_calls = Vec::new();
    for block in content {
        match block["type"].as_str() {
            Some("text") => text.push_str(block["text"].as_str().unwrap_or_default()),
            Some("tool_use") => tool_calls.push(ToolCall {
                id: block["id"].as_str().ok_or(AiError::BadResponse)?.to_owned(),
                kind: "function".to_owned(),
                function: crate::FunctionCall {
                    name: block["name"]
                        .as_str()
                        .ok_or(AiError::BadResponse)?
                        .to_owned(),
                    arguments: block["input"].to_string(),
                },
            }),
            _ => {} // thinking and other blocks: kept in `raw` only
        }
    }
    let u = &answer["usage"];
    let tokens = |k: &str| u32::try_from(u[k].as_u64().unwrap_or(0)).unwrap_or(u32::MAX);
    Ok(Completion {
        text,
        usage: TokenUsage {
            input_tokens: tokens("input_tokens")
                .saturating_add(tokens("cache_read_input_tokens"))
                .saturating_add(tokens("cache_creation_input_tokens")),
            output_tokens: tokens("output_tokens"),
        },
        finish_reason: answer["stop_reason"].as_str().map(finish),
        raw: (!tool_calls.is_empty()).then(|| Value::Array(content.clone())),
        tool_calls,
    })
}

async fn send(
    client: &AzureOpenAi,
    http: &reqwest::Client,
    body: &Value,
) -> Result<reqwest::Response, AiError> {
    let res = http
        .post(format!("{}/v1/messages", client.endpoint))
        .header("x-api-key", &client.api_key)
        .header("anthropic-version", API_VERSION)
        .json(body)
        .send()
        .await
        .map_err(|e| {
            tracing::warn!(error = %e, "AI provider request failed");
            AiError::Unavailable
        })?;
    let status = res.status();
    if !status.is_success() {
        let code = res
            .json::<Value>()
            .await
            .ok()
            .and_then(|b| b["error"]["type"].as_str().map(str::to_owned));
        return Err(error_for(status.as_u16(), code));
    }
    Ok(res)
}

/// Asks for a whole reply.
///
/// # Errors
/// See [`AiError`].
pub async fn complete(
    client: &AzureOpenAi,
    http: &reqwest::Client,
    model: &str,
    req: &ChatRequest,
) -> Result<Completion, AiError> {
    let res = send(client, http, &body(model, req)).await?;
    completion(res.json().await.map_err(|_| AiError::BadResponse)?)
}

/// Reads the Messages event stream a line at a time.
#[derive(Default)]
struct Reader {
    buffer: Vec<u8>,
    text: String,
    usage: TokenUsage,
    finish_reason: Option<String>,
    done: bool,
}

impl Reader {
    const MAX_LINE: usize = 1 << 20;

    fn feed(&mut self, bytes: &[u8], on_text: &mut impl FnMut(&str)) -> Result<(), AiError> {
        self.buffer.extend_from_slice(bytes);
        while let Some(end) = self.buffer.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.buffer.drain(..=end).collect();
            let line = std::str::from_utf8(&line).map_err(|_| AiError::BadResponse)?;
            let Some(data) = line.trim_end().strip_prefix("data:") else {
                continue;
            };
            let event: Value =
                serde_json::from_str(data.trim_start()).map_err(|_| AiError::BadResponse)?;
            let tokens = |v: &Value| u32::try_from(v.as_u64().unwrap_or(0)).unwrap_or(u32::MAX);
            match event["type"].as_str() {
                Some("message_start") => {
                    let u = &event["message"]["usage"];
                    self.usage.input_tokens = tokens(&u["input_tokens"])
                        .saturating_add(tokens(&u["cache_read_input_tokens"]))
                        .saturating_add(tokens(&u["cache_creation_input_tokens"]));
                }
                Some("content_block_delta") if event["delta"]["type"] == "text_delta" => {
                    if let Some(t) = event["delta"]["text"].as_str().filter(|t| !t.is_empty()) {
                        self.text.push_str(t);
                        on_text(t);
                    }
                }
                Some("message_delta") => {
                    if let Some(s) = event["delta"]["stop_reason"].as_str() {
                        self.finish_reason = Some(finish(s));
                    }
                    if event["usage"]["output_tokens"].is_u64() {
                        self.usage.output_tokens = tokens(&event["usage"]["output_tokens"]);
                    }
                }
                Some("message_stop") => self.done = true,
                Some("error") => return Err(AiError::Unavailable),
                _ => {}
            }
        }
        if self.buffer.len() > Self::MAX_LINE {
            return Err(AiError::BadResponse);
        }
        Ok(())
    }
}

/// Asks for a reply streamed piece by piece (no tools).
///
/// # Errors
/// See [`AiError`]. A stream that breaks off is `Unavailable`.
pub async fn stream(
    client: &AzureOpenAi,
    http: &reqwest::Client,
    model: &str,
    req: &ChatRequest,
    mut on_text: impl FnMut(&str),
) -> Result<Completion, AiError> {
    let mut b = body(model, req);
    b["stream"] = json!(true);
    let res = send(client, http, &b).await?;
    let mut reader = Reader::default();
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
    if !reader.done {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ToolSpec;

    #[test]
    fn builds_a_messages_request() {
        let call = ToolCall {
            id: "toolu_1".into(),
            kind: "function".into(),
            function: crate::FunctionCall {
                name: "weather".into(),
                arguments: "{\"city\":\"Dhaka\"}".into(),
            },
        };
        let req = ChatRequest {
            messages: vec![
                Message::new(Role::System, "Be brief."),
                Message::with_images("Look", vec!["data:image/png;base64,AAAA".into()]),
                Message::assistant_calls(
                    "",
                    vec![
                        call.clone(),
                        ToolCall {
                            id: "toolu_2".into(),
                            ..call
                        },
                    ],
                ),
                Message::tool_result("toolu_1", "31C"),
                Message::tool_result("toolu_2", "32C"),
            ],
            max_output_tokens: 1000,
            tools: vec![ToolSpec {
                name: "weather".into(),
                description: "Weather".into(),
                parameters: json!({ "type": "object" }),
            }],
        };
        let b = body("claude-opus-5-5", &req);
        assert_eq!(b["system"], "Be brief.");
        assert_eq!(b["max_tokens"], 1000);
        assert_eq!(
            b["messages"][0]["content"][0]["source"]["media_type"],
            "image/png"
        );
        assert_eq!(b["messages"][1]["content"][0]["input"]["city"], "Dhaka");
        assert_eq!(
            b["messages"][2]["content"].as_array().map(Vec::len),
            Some(2)
        );
        assert_eq!(b["messages"].as_array().map(Vec::len), Some(3));
        assert_eq!(b["tools"][0]["input_schema"]["type"], "object");
    }

    #[test]
    fn reads_answers_and_streams() {
        let c = completion(json!({
            "content": [
                { "type": "thinking", "thinking": "", "signature": "s" },
                { "type": "tool_use", "id": "toolu_1", "name": "weather", "input": { "city": "Dhaka" } }
            ],
            "stop_reason": "tool_use",
            "usage": { "input_tokens": 10, "cache_read_input_tokens": 5, "output_tokens": 7 }
        }))
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(c.finish_reason.as_deref(), Some("tool_calls"));
        assert_eq!(c.tool_calls[0].function.arguments, "{\"city\":\"Dhaka\"}");
        assert_eq!((c.usage.input_tokens, c.usage.output_tokens), (15, 7));
        // The turn goes back as written, thinking included.
        let m = Message::from_reply(&c);
        assert_eq!(assistant_blocks(&m)[0]["type"], "thinking");

        let mut seen = String::new();
        let mut r = Reader::default();
        let events = concat!(
            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":4}}}\n\n",
            "data: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"Hi\"}}\n",
            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":2}}\n",
            "data: {\"type\":\"message_stop\"}\n"
        );
        r.feed(events.as_bytes(), &mut |t| seen.push_str(t))
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(r.done);
        assert_eq!(
            (seen.as_str(), r.usage.input_tokens, r.usage.output_tokens),
            ("Hi", 4, 2)
        );
        assert_eq!(r.finish_reason.as_deref(), Some("stop"));
    }
}
