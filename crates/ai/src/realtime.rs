//! Azure OpenAI realtime voice models (`gpt-realtime`, `gpt-realtime-mini`):
//! a live, two-way conversation over a WebSocket.
//!
//! The server holds the connection (the key never reaches a browser),
//! passes audio both ways and reads the model's events. Two shapes:
//!
//! - no API version (the v1 API): `wss://{endpoint}/openai/v1/realtime?model={deployment}`
//!   and the generally available event shape;
//! - an API version: `wss://{endpoint}/openai/realtime?api-version=…&deployment=…`
//!   and the preview shape.
//!
//! Audio both ways is 24 kHz, 16-bit, mono PCM (little-endian).

use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use futures_util::{SinkExt as _, StreamExt as _};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{Connector, MaybeTlsStream, WebSocketStream};

use crate::azure::AzureOpenAi;
use crate::{AiError, ToolSpec};

/// Audio sample rate both ways.
pub const SAMPLE_RATE: u32 = 24_000;
/// Voices the realtime models offer.
pub const VOICES: &[&str] = &[
    "alloy", "ash", "ballad", "cedar", "coral", "echo", "marin", "sage", "shimmer", "verse",
];
/// The voice used when a model has none set.
pub const DEFAULT_VOICE: &str = "marin";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// A voice name the realtime models offer, or the default one.
#[must_use]
pub fn voice_or_default(voice: Option<&str>) -> &str {
    voice
        .and_then(|v| {
            VOICES
                .iter()
                .find(|x| x.eq_ignore_ascii_case(v.trim()))
                .copied()
        })
        .unwrap_or(DEFAULT_VOICE)
}

/// Which event shape the endpoint speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    /// The v1 API (generally available shape).
    Ga,
    /// An API version (preview shape).
    Preview,
}

/// How the conversation is set up.
#[derive(Clone, Debug)]
pub struct SessionSetup {
    pub instructions: String,
    pub voice: String,
    pub tools: Vec<ToolSpec>,
    /// A listening model's deployment on the same resource, so what the
    /// person says is written down too.
    pub transcribe_deployment: Option<String>,
    /// `bn`, `en` or `None`.
    pub language: Option<String>,
}

/// Tokens a reply used.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RealtimeUsage {
    /// Text read (instructions, tools, conversation text, pictures).
    pub text_in: u32,
    pub audio_in: u32,
    pub text_out: u32,
    pub audio_out: u32,
}

impl RealtimeUsage {
    #[must_use]
    pub fn input(&self) -> u32 {
        self.text_in.saturating_add(self.audio_in)
    }
    #[must_use]
    pub fn output(&self) -> u32 {
        self.text_out.saturating_add(self.audio_out)
    }
}

/// What the model said or did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The session is set up.
    Ready,
    /// The person started speaking (stop playing the reply).
    SpeechStarted,
    /// The person stopped speaking.
    SpeechStopped,
    /// Reply audio (PCM) for the item.
    Audio { item_id: String, pcm: Vec<u8> },
    /// Words of the reply as it speaks.
    ReplyText { delta: String },
    /// What the person said (when a listening model is set).
    Heard { text: String },
    /// The model wants an action run.
    Call {
        call_id: String,
        name: String,
        arguments: String,
    },
    /// A reply ended (`status`: `completed`, `cancelled`, `failed`, …).
    Done {
        status: String,
        usage: RealtimeUsage,
    },
    /// The model reported a problem.
    Failed { code: String },
    /// Anything else.
    Other,
}

fn num(v: &Value, path: &[&str]) -> u32 {
    let mut cur = v;
    for p in path {
        match cur.get(p) {
            Some(n) => cur = n,
            None => return 0,
        }
    }
    cur.as_u64()
        .map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX))
}

fn text(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// Reads one event the model sent (both shapes).
#[must_use]
pub fn parse_event(raw: &str) -> Event {
    let Ok(v) = serde_json::from_str::<Value>(raw) else {
        return Event::Other;
    };
    match v.get("type").and_then(Value::as_str).unwrap_or_default() {
        "session.updated" => Event::Ready,
        "input_audio_buffer.speech_started" => Event::SpeechStarted,
        "input_audio_buffer.speech_stopped" => Event::SpeechStopped,
        "response.output_audio.delta" | "response.audio.delta" => {
            match base64::engine::general_purpose::STANDARD.decode(text(&v, "delta")) {
                Ok(pcm) => Event::Audio {
                    item_id: text(&v, "item_id"),
                    pcm,
                },
                Err(_) => Event::Other,
            }
        }
        "response.output_audio_transcript.delta" | "response.audio_transcript.delta" => {
            Event::ReplyText {
                delta: text(&v, "delta"),
            }
        }
        "conversation.item.input_audio_transcription.completed" => Event::Heard {
            text: text(&v, "transcript").trim().to_owned(),
        },
        "response.function_call_arguments.done" => Event::Call {
            call_id: text(&v, "call_id"),
            name: text(&v, "name"),
            arguments: text(&v, "arguments"),
        },
        "response.done" => {
            let r = v.get("response").cloned().unwrap_or(Value::Null);
            let u = r.get("usage").cloned().unwrap_or(Value::Null);
            let audio_in = num(&u, &["input_token_details", "audio_tokens"]);
            let audio_out = num(&u, &["output_token_details", "audio_tokens"]);
            Event::Done {
                status: text(&r, "status"),
                usage: RealtimeUsage {
                    // Text and picture tokens are both priced as text.
                    text_in: num(&u, &["input_tokens"]).saturating_sub(audio_in),
                    audio_in,
                    text_out: num(&u, &["output_tokens"]).saturating_sub(audio_out),
                    audio_out,
                },
            }
        }
        "error" => {
            let e = v.get("error").cloned().unwrap_or(Value::Null);
            let code = e
                .get("code")
                .and_then(Value::as_str)
                .or_else(|| e.get("type").and_then(Value::as_str))
                .unwrap_or("error");
            Event::Failed {
                code: code.chars().take(80).collect(),
            }
        }
        _ => Event::Other,
    }
}

fn tool_json(t: &ToolSpec) -> Value {
    json!({ "type": "function", "name": t.name, "description": t.description, "parameters": t.parameters })
}

/// The `session.update` that sets the conversation up.
#[must_use]
pub fn session_update(dialect: Dialect, s: &SessionSetup) -> Value {
    let tools: Vec<Value> = s.tools.iter().map(tool_json).collect();
    let transcription = s.transcribe_deployment.as_ref().map(|d| match &s.language {
        Some(l) => json!({ "model": d, "language": l }),
        None => json!({ "model": d }),
    });
    match dialect {
        Dialect::Ga => {
            let mut input = json!({
                "format": { "type": "audio/pcm", "rate": SAMPLE_RATE },
                "turn_detection": { "type": "server_vad", "create_response": true, "interrupt_response": true },
            });
            if let Some(t) = transcription {
                input["transcription"] = t;
            }
            json!({ "type": "session.update", "session": {
                "type": "realtime",
                "instructions": s.instructions,
                "output_modalities": ["audio"],
                "audio": {
                    "input": input,
                    "output": { "format": { "type": "audio/pcm", "rate": SAMPLE_RATE }, "voice": s.voice },
                },
                "tools": tools,
                "tool_choice": "auto",
            }})
        }
        Dialect::Preview => {
            let mut session = json!({
                "modalities": ["audio", "text"],
                "instructions": s.instructions,
                "voice": s.voice,
                "input_audio_format": "pcm16",
                "output_audio_format": "pcm16",
                "turn_detection": { "type": "server_vad", "create_response": true, "interrupt_response": true },
                "tools": tools,
                "tool_choice": "auto",
            });
            if let Some(t) = transcription {
                session["input_audio_transcription"] = t;
            }
            json!({ "type": "session.update", "session": session })
        }
    }
}

/// Audio the person said.
#[must_use]
pub fn append_audio(pcm: &[u8]) -> Value {
    json!({ "type": "input_audio_buffer.append",
            "audio": base64::engine::general_purpose::STANDARD.encode(pcm) })
}

/// The person heard only `ms` of the item before they spoke.
#[must_use]
pub fn truncate(item_id: &str, ms: u32) -> Value {
    json!({ "type": "conversation.item.truncate", "item_id": item_id,
            "content_index": 0, "audio_end_ms": ms })
}

/// What an action returned.
#[must_use]
pub fn call_output(call_id: &str, output: &str) -> Value {
    json!({ "type": "conversation.item.create",
            "item": { "type": "function_call_output", "call_id": call_id, "output": output } })
}

/// Ask for a reply now.
#[must_use]
pub fn reply_now() -> Value {
    json!({ "type": "response.create" })
}

/// A picture for the model to look at (a JPEG `data:` URL). Only the v1
/// API's models see pictures; `None` for the preview shape.
#[must_use]
pub fn picture(dialect: Dialect, data_url: &str) -> Option<Value> {
    (dialect == Dialect::Ga).then(|| {
        json!({ "type": "conversation.item.create", "item": {
            "type": "message", "role": "user",
            "content": [{ "type": "input_image", "image_url": data_url }],
        }})
    })
}

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// A live connection to a realtime model.
pub struct RealtimeConnection {
    ws: Ws,
    pub dialect: Dialect,
}

impl std::fmt::Debug for RealtimeConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RealtimeConnection")
            .field("dialect", &self.dialect)
            .finish_non_exhaustive()
    }
}

fn tls() -> Option<Connector> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .ok()?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Some(Connector::Rustls(Arc::new(config)))
}

/// The WebSocket address for a deployment.
#[must_use]
pub fn address(client: &AzureOpenAi, deployment: &str) -> (String, Dialect) {
    let ws = if let Some(rest) = client.endpoint.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = client.endpoint.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        client.endpoint.clone()
    };
    let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
    match &client.api_version {
        None => (
            format!("{ws}/openai/v1/realtime?model={}", enc(deployment)),
            Dialect::Ga,
        ),
        Some(v) => (
            format!(
                "{ws}/openai/realtime?api-version={}&deployment={}",
                enc(v),
                enc(deployment)
            ),
            Dialect::Preview,
        ),
    }
}

impl RealtimeConnection {
    /// Connects and sets the session up; waits until the model confirms.
    ///
    /// # Errors
    /// `KeyRejected`, `DeploymentNotFound`, `RateLimited`, `Unavailable`,
    /// `Rejected` (the model refused the setup).
    pub async fn open(
        client: &AzureOpenAi,
        deployment: &str,
        setup: &SessionSetup,
    ) -> Result<Self, AiError> {
        let (address, dialect) = address(client, deployment);
        let mut request = address
            .into_client_request()
            .map_err(|_| AiError::Unavailable)?;
        let key = HeaderValue::from_str(&client.api_key).map_err(|_| AiError::KeyRejected)?;
        request.headers_mut().insert("api-key", key);
        let mut config = WebSocketConfig::default();
        config.max_message_size = Some(16 << 20);
        config.max_frame_size = Some(16 << 20);
        let connecting =
            tokio_tungstenite::connect_async_tls_with_config(request, Some(config), false, tls());
        let (ws, _) = match tokio::time::timeout(CONNECT_TIMEOUT, connecting).await {
            Ok(Ok(c)) => c,
            Ok(Err(WsError::Http(res))) => {
                return Err(match res.status().as_u16() {
                    401 | 403 => AiError::KeyRejected,
                    404 => AiError::DeploymentNotFound,
                    429 => AiError::RateLimited,
                    _ => AiError::Unavailable,
                });
            }
            _ => return Err(AiError::Unavailable),
        };
        let mut conn = Self { ws, dialect };
        conn.send(&session_update(dialect, setup)).await?;
        let wait = async {
            loop {
                match conn.next().await {
                    Some(Event::Ready) => return Ok(()),
                    Some(Event::Failed { code }) => return Err(AiError::Rejected { code }),
                    Some(_) => {}
                    None => return Err(AiError::Unavailable),
                }
            }
        };
        tokio::time::timeout(CONNECT_TIMEOUT, wait)
            .await
            .map_err(|_| AiError::Unavailable)??;
        Ok(conn)
    }

    /// Sends one event.
    ///
    /// # Errors
    /// `Unavailable` when the connection is gone.
    pub async fn send(&mut self, event: &Value) -> Result<(), AiError> {
        self.ws
            .send(Message::text(event.to_string()))
            .await
            .map_err(|_| AiError::Unavailable)
    }

    /// The next event, or `None` when the connection closed.
    pub async fn next(&mut self) -> Option<Event> {
        loop {
            match self.ws.next().await? {
                Ok(Message::Text(t)) => return Some(parse_event(t.as_str())),
                Ok(Message::Close(_)) | Err(_) => return None,
                Ok(_) => {}
            }
        }
    }

    /// Closes the connection.
    pub async fn close(mut self) {
        let _ = self.ws.close(None).await;
    }
}

/// Something the person typed.
#[must_use]
pub fn user_text(text: &str) -> Value {
    json!({ "type": "conversation.item.create", "item": {
        "type": "message", "role": "user",
        "content": [{ "type": "input_text", "text": text }],
    }})
}

/// A test call for staff: connects, asks for a short spoken hello and
/// returns its words and usage.
///
/// # Errors
/// See [`RealtimeConnection::open`]; `Rejected` when the reply failed.
pub async fn check(
    client: &AzureOpenAi,
    deployment: &str,
    voice: &str,
) -> Result<(String, RealtimeUsage), AiError> {
    let setup = SessionSetup {
        instructions: "You are checking that a connection works. Answer in one short line."
            .to_owned(),
        voice: voice.to_owned(),
        tools: Vec::new(),
        transcribe_deployment: None,
        language: None,
    };
    let mut conn = RealtimeConnection::open(client, deployment, &setup).await?;
    conn.send(&user_text("Say hello in English and in Bangla."))
        .await?;
    conn.send(&reply_now()).await?;
    let mut words = String::new();
    let mut audio = 0usize;
    let wait = async {
        loop {
            match conn.next().await {
                Some(Event::ReplyText { delta }) => words.push_str(&delta),
                Some(Event::Audio { pcm, .. }) => audio += pcm.len(),
                Some(Event::Done { status, usage }) => {
                    return if status == "completed" {
                        Ok(usage)
                    } else {
                        Err(AiError::Rejected { code: status })
                    };
                }
                Some(Event::Failed { code }) => return Err(AiError::Rejected { code }),
                Some(_) => {}
                None => return Err(AiError::Unavailable),
            }
        }
    };
    let usage = tokio::time::timeout(Duration::from_secs(30), wait)
        .await
        .map_err(|_| AiError::Unavailable)??;
    conn.close().await;
    let seconds = audio / (SAMPLE_RATE as usize * 2);
    let words = words.trim();
    Ok((
        if words.is_empty() {
            format!("{seconds} s of audio")
        } else {
            format!("{words} ({seconds} s of audio)")
        },
        usage,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(version: Option<&str>) -> AzureOpenAi {
        AzureOpenAi {
            endpoint: "https://acme.openai.azure.com".into(),
            api_key: "k".into(),
            api_version: version.map(str::to_owned),
            flavor: crate::azure::Flavor::Azure,
        }
    }

    #[test]
    fn addresses() {
        assert_eq!(
            address(&client(None), "gpt-realtime"),
            (
                "wss://acme.openai.azure.com/openai/v1/realtime?model=gpt-realtime".into(),
                Dialect::Ga
            )
        );
        let (a, d) = address(&client(Some("2025-04-01-preview")), "rt");
        assert_eq!(d, Dialect::Preview);
        assert!(a.ends_with("/openai/realtime?api-version=2025-04-01-preview&deployment=rt"));
    }

    #[test]
    fn reads_events() {
        assert_eq!(
            parse_event(r#"{"type":"response.output_audio.delta","item_id":"i1","delta":"AAEC"}"#),
            Event::Audio {
                item_id: "i1".into(),
                pcm: vec![0, 1, 2]
            }
        );
        assert_eq!(
            parse_event(r#"{"type":"response.audio_transcript.delta","delta":"Hi"}"#),
            Event::ReplyText { delta: "Hi".into() }
        );
        let done = parse_event(
            r#"{"type":"response.done","response":{"status":"completed","usage":{"input_tokens":120,"output_tokens":60,
               "input_token_details":{"audio_tokens":20,"text_tokens":100},"output_token_details":{"audio_tokens":50,"text_tokens":10}}}}"#,
        );
        assert_eq!(
            done,
            Event::Done {
                status: "completed".into(),
                usage: RealtimeUsage {
                    text_in: 100,
                    audio_in: 20,
                    text_out: 10,
                    audio_out: 50
                }
            }
        );
        assert_eq!(
            parse_event(r#"{"type":"error","error":{"code":"invalid_value"}}"#),
            Event::Failed {
                code: "invalid_value".into()
            }
        );
        assert_eq!(parse_event("nope"), Event::Other);
    }

    #[test]
    fn sets_sessions_up() {
        let setup = SessionSetup {
            instructions: "be kind".into(),
            voice: "marin".into(),
            tools: vec![ToolSpec {
                name: "open_page".into(),
                description: "d".into(),
                parameters: json!({"type":"object"}),
            }],
            transcribe_deployment: Some("gpt-4o-mini-transcribe".into()),
            language: Some("bn".into()),
        };
        let ga = session_update(Dialect::Ga, &setup);
        assert_eq!(ga["session"]["type"], "realtime");
        assert_eq!(ga["session"]["audio"]["output"]["voice"], "marin");
        assert_eq!(
            ga["session"]["audio"]["input"]["transcription"]["language"],
            "bn"
        );
        assert_eq!(ga["session"]["tools"][0]["type"], "function");
        let pre = session_update(Dialect::Preview, &setup);
        assert_eq!(pre["session"]["input_audio_format"], "pcm16");
        assert!(picture(Dialect::Preview, "data:").is_none());
        assert_eq!(voice_or_default(Some("CEDAR")), "cedar");
        assert_eq!(voice_or_default(Some("nova")), DEFAULT_VOICE);
    }
}
