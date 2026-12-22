//! Tools on MCP servers (Model Context Protocol, "Streamable HTTP").
//!
//! Staff point Dhabok at a remote MCP server; its tools are listed and the
//! chosen ones become agent tools. Every request goes through the same
//! checks as web tools ([`crate::tools::pinned_client`]): HTTPS, an allowed
//! domain, public addresses only, no redirects, the platform's wait and
//! answer size. Each call opens its own short session (initialize, then the
//! request), so nothing is kept between calls.

use std::time::Instant;

use futures_util::StreamExt as _;
use serde_json::{Value, json};
use url::Url;

use crate::tools::{CallLimits, CallOutcome, McpTool, ToolDef, failed, millis, pinned_client};

/// The protocol version Dhabok speaks.
pub const PROTOCOL_VERSION: &str = "2025-06-18";
/// Most tools read from one server.
pub const MAX_TOOLS: usize = 100;
/// Largest input schema kept for one tool.
const MAX_SCHEMA_BYTES: usize = 16 * 1024;

/// A connection to one server for one short session.
struct Session<'a> {
    client: reqwest::Client,
    url: Url,
    secret: Option<&'a (String, String)>,
    limits: &'a CallLimits,
    id: Option<String>,
    next: u64,
}

/// The JSON-RPC answer to request `id` in a response body: plain JSON, or
/// a stream of server-sent events (`data:` lines).
fn answer_in(body: &str, event_stream: bool, id: u64) -> Option<Value> {
    let pick = |v: Value| -> Option<Value> {
        let matches = |m: &Value| m["id"].as_u64() == Some(id);
        match v {
            Value::Array(items) => items.into_iter().find(matches),
            m if matches(&m) => Some(m),
            _ => None,
        }
    };
    if !event_stream {
        return serde_json::from_str(body).ok().and_then(pick);
    }
    // Events are separated by a blank line; an event's data may span lines.
    body.replace("\r\n", "\n")
        .split("\n\n")
        .filter_map(|event| {
            let data: Vec<&str> = event
                .lines()
                .filter_map(|l| l.strip_prefix("data:"))
                .map(|d| d.strip_prefix(' ').unwrap_or(d))
                .collect();
            (!data.is_empty()).then(|| data.join("\n"))
        })
        .filter_map(|d| serde_json::from_str::<Value>(&d).ok())
        .find_map(pick)
}

impl<'a> Session<'a> {
    async fn open(
        url: &str,
        secret: Option<&'a (String, String)>,
        limits: &'a CallLimits,
    ) -> Result<Self, (&'static str, &'static str)> {
        let url = Url::parse(url).map_err(|_| ("invalid_address", "the address is not valid"))?;
        let client = pinned_client(&url, limits).await?;
        let mut s = Self {
            client,
            url,
            secret,
            limits,
            id: None,
            next: 1,
        };
        let init = s
            .request(
                "initialize",
                json!({
                    "protocolVersion": PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": { "name": "dhabok", "version": "1.0" },
                }),
            )
            .await?;
        if !init["protocolVersion"].is_string() {
            return Err(("bad_response", "the server did not start a session"));
        }
        s.notify("notifications/initialized").await?;
        Ok(s)
    }

    fn post(&self, body: &Value) -> reqwest::RequestBuilder {
        let mut req = self
            .client
            .post(self.url.clone())
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", PROTOCOL_VERSION)
            .json(body);
        if let Some(id) = &self.id {
            req = req.header("mcp-session-id", id);
        }
        if let Some((name, value)) = self.secret {
            req = req.header(name.as_str(), value.as_str());
        }
        req
    }

    async fn notify(&mut self, method: &str) -> Result<(), (&'static str, &'static str)> {
        let res = self
            .post(&json!({ "jsonrpc": "2.0", "method": method }))
            .send()
            .await
            .map_err(|_| ("unreachable", "the server could not be reached"))?;
        if res.status().is_success() {
            Ok(())
        } else {
            Err(("http_error", "the server refused the session"))
        }
    }

    async fn request(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<Value, (&'static str, &'static str)> {
        let id = self.next;
        self.next += 1;
        let res = self
            .post(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    ("timeout", "the server took too long")
                } else {
                    ("unreachable", "the server could not be reached")
                }
            })?;
        match res.status().as_u16() {
            200..=299 => {}
            401 | 403 => return Err(("credentials_rejected", "the server refused the key")),
            _ => return Err(("http_error", "the server answered with an error")),
        }
        if let Some(sid) = res
            .headers()
            .get("mcp-session-id")
            .and_then(|v| v.to_str().ok())
            .filter(|v| v.len() <= 200 && v.chars().all(|c| c.is_ascii_graphic()))
        {
            self.id = Some(sid.to_owned());
        }
        let event_stream = res
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("text/event-stream"));
        let mut stream = res.bytes_stream();
        let mut bytes: Vec<u8> = Vec::new();
        loop {
            match tokio::time::timeout(self.limits.timeout, stream.next()).await {
                Ok(Some(Ok(chunk))) => {
                    if bytes.len() + chunk.len() > self.limits.max_response_bytes {
                        return Err(("too_large", "the answer was too large"));
                    }
                    bytes.extend_from_slice(&chunk);
                    // A stream may stay open after the answer: stop once it's here.
                    if event_stream
                        && answer_in(&String::from_utf8_lossy(&bytes), true, id).is_some()
                    {
                        break;
                    }
                }
                Ok(None) => break,
                Ok(Some(Err(_))) | Err(_) => {
                    return Err(("timeout", "the answer stopped part-way"));
                }
            }
        }
        let message = answer_in(&String::from_utf8_lossy(&bytes), event_stream, id)
            .ok_or(("bad_response", "the server's answer could not be read"))?;
        if message.get("error").is_some() {
            return Err(("server_error", "the server could not do it"));
        }
        Ok(message["result"].clone())
    }
}

/// A tool from a server's list, if it can be offered to a model.
fn tool_in(v: &Value) -> Option<McpTool> {
    let name = v["name"].as_str()?.trim();
    if name.is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
        return None;
    }
    let mut schema = v
        .get("inputSchema")
        .cloned()
        .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
    if schema["type"] != "object" || schema.to_string().len() > MAX_SCHEMA_BYTES {
        return None;
    }
    if schema.get("properties").is_none() {
        schema["properties"] = json!({});
    }
    let description: String = v["description"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .take(1000)
        .collect();
    Some(McpTool {
        name: name.to_owned(),
        description,
        input_schema: schema,
    })
}

/// The tools a server offers (at most [`MAX_TOOLS`]).
///
/// # Errors
/// A short code and what went wrong, in words.
pub async fn list_tools(
    url: &str,
    secret: Option<&(String, String)>,
    limits: &CallLimits,
) -> Result<Vec<McpTool>, (&'static str, &'static str)> {
    let mut s = Session::open(url, secret, limits).await?;
    let mut out = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..5 {
        let params = cursor
            .as_ref()
            .map_or_else(|| json!({}), |c| json!({ "cursor": c }));
        let page = s.request("tools/list", params).await?;
        out.extend(
            page["tools"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(tool_in),
        );
        cursor = page["nextCursor"].as_str().map(str::to_owned);
        if cursor.is_none() || out.len() >= MAX_TOOLS {
            break;
        }
    }
    out.truncate(MAX_TOOLS);
    Ok(out)
}

/// The text of a tool's result: its text parts, with a note for others.
fn result_text(result: &Value) -> String {
    let parts: Vec<String> = result["content"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| match c["type"].as_str() {
            Some("text") => c["text"].as_str().unwrap_or_default().to_owned(),
            Some("resource") => c["resource"]["text"]
                .as_str()
                .map_or_else(|| "[A file.]".to_owned(), str::to_owned),
            Some("image") => "[An image.]".to_owned(),
            Some("audio") => "[A sound clip.]".to_owned(),
            _ => String::new(),
        })
        .filter(|t| !t.is_empty())
        .collect();
    if parts.is_empty() {
        result
            .get("structuredContent")
            .map(Value::to_string)
            .unwrap_or_default()
    } else {
        parts.join("\n")
    }
}

/// Calls a tool on its MCP server for the model. Never fails: problems are
/// described in the outcome.
pub async fn call(def: &ToolDef, raw_args: &str, limits: &CallLimits) -> CallOutcome {
    let started = Instant::now();
    let Some(tool) = &def.mcp else {
        return failed("invalid_tool", started, "the tool is not set up");
    };
    let args: Value = if raw_args.trim().is_empty() {
        json!({})
    } else {
        match serde_json::from_str(raw_args) {
            Ok(v @ Value::Object(_)) => v,
            _ => {
                return failed(
                    "invalid_arguments",
                    started,
                    "the arguments don't fit the tool",
                );
            }
        }
    };
    let mut session = match Session::open(&def.url_template, def.secret.as_ref(), limits).await {
        Ok(s) => s,
        Err((code, text)) => return failed(code, started, text),
    };
    let result = match session
        .request(
            "tools/call",
            json!({ "name": tool.name, "arguments": args }),
        )
        .await
    {
        Ok(r) => r,
        Err((code, text)) => return failed(code, started, text),
    };
    let text = result_text(&result);
    let error = (result["isError"].as_bool() == Some(true)).then_some("tool_error");
    CallOutcome {
        response_bytes: u32::try_from(text.len()).unwrap_or(u32::MAX),
        text: if error.is_some() {
            format!("The tool reported a problem: {text}")
        } else {
            text
        },
        error,
        http_status: None,
        latency_ms: millis(started),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_read_from_json_and_event_streams() {
        let plain = r#"{"jsonrpc":"2.0","id":2,"result":{"ok":true}}"#;
        assert_eq!(
            answer_in(plain, false, 2).map(|m| m["result"]["ok"].clone()),
            Some(json!(true))
        );
        assert_eq!(answer_in(plain, false, 3), None);
        let stream = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}\n\n\
                      event: message\r\ndata: {\"jsonrpc\":\"2.0\",\"id\":7,\r\ndata: \"result\":{\"n\":1}}\r\n\r\n";
        assert_eq!(
            answer_in(stream, true, 7).map(|m| m["result"]["n"].clone()),
            Some(json!(1))
        );
        let batch = r#"[{"jsonrpc":"2.0","id":1,"result":1},{"jsonrpc":"2.0","id":4,"result":4}]"#;
        assert_eq!(
            answer_in(batch, false, 4).map(|m| m["result"].clone()),
            Some(json!(4))
        );
    }

    #[test]
    fn tools_and_results_are_checked() {
        let t = tool_in(
            &json!({ "name": "get_weather", "description": "Weather\u{0}now",
            "inputSchema": { "type": "object", "properties": { "city": { "type": "string" } } } }),
        );
        assert_eq!(
            t.as_ref().map(|t| t.description.as_str()),
            Some("Weathernow")
        );
        assert!(tool_in(&json!({ "name": "x", "inputSchema": { "type": "string" } })).is_none());
        assert!(tool_in(&json!({ "description": "no name" })).is_none());
        assert_eq!(
            tool_in(&json!({ "name": "bare" })).map(|t| t.input_schema),
            Some(json!({ "type": "object", "properties": {} }))
        );
        let r = json!({ "content": [ { "type": "text", "text": "22°C" }, { "type": "image", "data": "…" } ] });
        assert_eq!(result_text(&r), "22°C\n[An image.]");
        assert_eq!(
            result_text(&json!({ "content": [], "structuredContent": { "t": 1 } })),
            "{\"t\":1}"
        );
    }
}
