//! Listening, speaking and pictures with an Azure OpenAI resource: the same
//! endpoint and key as its chat models, other deployments
//! (`gpt-4o-mini-transcribe` or `whisper`, `gpt-4o-mini-tts`, `gpt-image-1`).
//!
//! Listening hears the language by itself (Bangla or English); speaking reads
//! any language with the chosen voice; pictures come back as PNG.

use base64::Engine as _;
use serde::Deserialize;
use serde_json::json;

use crate::AiError;
use crate::azure::{AzureOpenAi, error_for};

/// Voices the speaking models offer.
pub const VOICES: &[&str] = &[
    "alloy", "ash", "ballad", "coral", "echo", "fable", "nova", "onyx", "sage", "shimmer", "verse",
];
/// The voice used when a model has none set.
pub const DEFAULT_VOICE: &str = "coral";
/// Longest picture description, in characters.
pub const MAX_PROMPT_CHARS: usize = 4_000;
/// Picture sizes offered.
pub const SIZES: &[&str] = &["1024x1024", "1024x1536", "1536x1024"];

#[derive(Deserialize)]
struct ErrorBody {
    error: Option<ErrorDetail>,
}

#[derive(Deserialize)]
struct ErrorDetail {
    #[serde(default)]
    code: Option<String>,
}

#[derive(Deserialize)]
struct TranscriptBody {
    #[serde(default)]
    text: String,
}

#[derive(Deserialize)]
struct ImageData {
    #[serde(default)]
    b64_json: Option<String>,
}

#[derive(Deserialize)]
struct ImageBody {
    #[serde(default)]
    data: Vec<ImageData>,
}

/// A multipart form with one file and some text fields.
fn multipart(boundary: &str, fields: &[(&str, &str)], file: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(file.len() + 512);
    for (name, value) in fields {
        out.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
            )
            .as_bytes(),
        );
    }
    out.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
        )
        .as_bytes(),
    );
    out.extend_from_slice(file);
    out.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    out
}

async fn failure(res: reqwest::Response) -> AiError {
    let status = res.status().as_u16();
    let code = res
        .json::<ErrorBody>()
        .await
        .ok()
        .and_then(|b| b.error)
        .and_then(|e| e.code);
    error_for(status, code)
}

fn unreachable(e: &reqwest::Error) -> AiError {
    tracing::warn!(error = %e, "AI provider request failed");
    AiError::Unavailable
}

impl AzureOpenAi {
    /// The address of one of the provider's operations (`audio/speech`, …).
    #[must_use]
    pub fn operation_url(&self, deployment: &str, operation: &str) -> String {
        match &self.api_version {
            None => format!("{}/openai/v1/{operation}", self.endpoint),
            Some(v) => format!(
                "{}/openai/deployments/{deployment}/{operation}?api-version={v}",
                self.endpoint
            ),
        }
    }

    /// What was said in a recording (WAV). `language` (`bn`, `en`) helps
    /// when known; without it the model hears the language itself.
    ///
    /// # Errors
    /// See [`AiError`].
    pub async fn transcribe(
        &self,
        http: &reqwest::Client,
        deployment: &str,
        language: Option<&str>,
        wav: Vec<u8>,
    ) -> Result<String, AiError> {
        let boundary = format!("dhabok{}", uuid::Uuid::now_v7().simple());
        let mut fields = vec![("response_format", "json")];
        if self.api_version.is_none() {
            fields.push(("model", deployment));
        }
        if let Some(l) = language {
            fields.push(("language", l));
        }
        let res = http
            .post(self.operation_url(deployment, "audio/transcriptions"))
            .header("api-key", &self.api_key)
            .header(
                "Content-Type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(multipart(&boundary, &fields, &wav))
            .send()
            .await
            .map_err(|e| unreachable(&e))?;
        if !res.status().is_success() {
            return Err(failure(res).await);
        }
        let body: TranscriptBody = res.json().await.map_err(|_| AiError::BadResponse)?;
        Ok(body.text.trim().to_owned())
    }

    /// `text` read aloud with `voice`, as MP3.
    ///
    /// # Errors
    /// See [`AiError`].
    pub async fn speak(
        &self,
        http: &reqwest::Client,
        deployment: &str,
        voice: &str,
        text: &str,
    ) -> Result<Vec<u8>, AiError> {
        let mut body = json!({ "input": text, "voice": voice, "response_format": "mp3" });
        body["model"] = json!(deployment);
        let res = http
            .post(self.operation_url(deployment, "audio/speech"))
            .header("api-key", &self.api_key)
            .json(&body)
            .send()
            .await
            .map_err(|e| unreachable(&e))?;
        if !res.status().is_success() {
            return Err(failure(res).await);
        }
        let audio = res.bytes().await.map_err(|_| AiError::BadResponse)?;
        if audio.is_empty() {
            return Err(AiError::BadResponse);
        }
        Ok(audio.to_vec())
    }

    /// A picture (PNG) drawn from `prompt`, at `size` (one of [`SIZES`]).
    ///
    /// # Errors
    /// See [`AiError`].
    pub async fn draw(
        &self,
        http: &reqwest::Client,
        deployment: &str,
        prompt: &str,
        size: &str,
    ) -> Result<Vec<u8>, AiError> {
        let body = json!({ "model": deployment, "prompt": prompt, "size": size, "n": 1 });
        let res = http
            .post(self.operation_url(deployment, "images/generations"))
            .header("api-key", &self.api_key)
            .json(&body)
            .send()
            .await
            .map_err(|e| unreachable(&e))?;
        if !res.status().is_success() {
            return Err(failure(res).await);
        }
        let body: ImageBody = res.json().await.map_err(|_| AiError::BadResponse)?;
        let b64 = body
            .data
            .into_iter()
            .find_map(|d| d.b64_json)
            .ok_or(AiError::BadResponse)?;
        base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .map_err(|_| AiError::BadResponse)
    }
}

/// A voice name the speaking models offer, or the default one.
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

#[cfg(test)]
mod tests {
    use super::*;

    fn client(version: Option<&str>) -> AzureOpenAi {
        use crate::azure::Flavor;
        AzureOpenAi {
            endpoint: "https://acme.openai.azure.com".into(),
            api_key: "secret".into(),
            api_version: version.map(Into::into),
            flavor: Flavor::default(),
        }
    }

    #[test]
    fn builds_operation_addresses() {
        assert_eq!(
            client(None).operation_url("tts", "audio/speech"),
            "https://acme.openai.azure.com/openai/v1/audio/speech"
        );
        assert_eq!(
            client(Some("2025-04-01-preview")).operation_url("tts", "audio/speech"),
            "https://acme.openai.azure.com/openai/deployments/tts/audio/speech?api-version=2025-04-01-preview"
        );
    }

    #[test]
    fn builds_a_multipart_form() {
        let body = multipart("b", &[("model", "whisper")], b"RIFF");
        let text = String::from_utf8_lossy(&body);
        assert!(text.starts_with(
            "--b\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nwhisper\r\n"
        ));
        assert!(text.contains(
            "filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFF\r\n--b--\r\n"
        ));
    }

    #[test]
    fn picks_voices() {
        assert_eq!(voice_or_default(Some("Nova")), "nova");
        assert_eq!(voice_or_default(Some("x")), DEFAULT_VOICE);
        assert_eq!(voice_or_default(None), DEFAULT_VOICE);
    }
}
