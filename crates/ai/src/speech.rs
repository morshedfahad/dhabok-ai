//! Azure Speech: listening (speech to text) and speaking (text to speech),
//! over its plain REST interface.
//!
//! Listening takes a short recording (16 kHz, 16-bit, mono WAV, as the web
//! app records it) and returns what was said. Speaking takes text and a voice
//! name and returns MP3 audio. Prices count seconds of audio and characters.

use serde::Deserialize;

use crate::AiError;
use crate::azure::error_for;
use crate::endpoint::speech_hosts;

/// Longest recording accepted, in seconds.
pub const MAX_SECONDS: u32 = 30;
/// Most characters spoken in one go (Azure allows more; replies are cut).
pub const MAX_SPEAK_CHARS: usize = 2_000;

/// One Azure Speech resource.
#[derive(Clone)]
pub struct AzureSpeech {
    /// As checked by [`crate::endpoint::check_azure_speech`].
    pub endpoint: String,
    pub api_key: String,
}

impl std::fmt::Debug for AzureSpeech {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AzureSpeech")
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}

/// A recording's length, read from its WAV header. `None` unless it is the
/// format the web app sends: PCM, 16-bit, mono, 16 kHz.
#[must_use]
pub fn wav_seconds(wav: &[u8]) -> Option<f64> {
    let u16_at = |i: usize| wav.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_at = |i: usize| {
        wav.get(i..i + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    };
    if wav.get(0..4)? != b"RIFF" || wav.get(8..12)? != b"WAVE" || wav.get(12..16)? != b"fmt " {
        return None;
    }
    let format_ok =
        u16_at(20)? == 1 && u16_at(22)? == 1 && u32_at(24)? == 16_000 && u16_at(34)? == 16;
    if !format_ok {
        return None;
    }
    // The data chunk follows the format chunk (and any others before it).
    let mut at = 20 + usize::try_from(u32_at(16)?).ok()?;
    loop {
        let id = wav.get(at..at + 4)?;
        let len = usize::try_from(u32_at(at + 4)?).ok()?;
        if id == b"data" {
            let bytes = len.min(wav.len().saturating_sub(at + 8));
            #[allow(clippy::cast_precision_loss)]
            return Some(bytes as f64 / 32_000.0);
        }
        at = at.checked_add(8 + len)?;
    }
}

/// The language a voice name or listening language starts with: `bn` for
/// `bn-BD-NabanitaNeural` or `bn-IN`.
#[must_use]
pub fn language_of(deployment: &str) -> String {
    deployment
        .split('-')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

/// The locale part of a voice name: `bn-BD` for `bn-BD-NabanitaNeural`.
#[must_use]
pub fn locale_of_voice(voice: &str) -> String {
    voice.split('-').take(2).collect::<Vec<_>>().join("-")
}

fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && c != '\n' && c != '\t' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// The SSML document for one spoken text.
#[must_use]
pub fn ssml(voice: &str, text: &str) -> String {
    format!(
        "<speak version='1.0' xml:lang='{locale}'><voice name='{voice}'>{text}</voice></speak>",
        locale = escape_xml(&locale_of_voice(voice)),
        voice = escape_xml(voice),
        text = escape_xml(text),
    )
}

/// Plain words for speaking: markdown marks, links and code are dropped,
/// and it is cut to [`MAX_SPEAK_CHARS`] at a sentence end where possible.
#[must_use]
pub fn speakable(text: &str) -> String {
    let mut out = String::new();
    let mut in_code = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            continue;
        }
        let line = line
            .trim_start_matches(|c: char| c == '#' || c == '>' || c.is_whitespace())
            .trim_start_matches("- ")
            .trim_start_matches("* ");
        let mut cleaned = String::new();
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '*' | '_' | '`' | '|' => {}
                // [label](url) → label
                ']' if chars.peek() == Some(&'(') => {
                    for n in chars.by_ref() {
                        if n == ')' {
                            break;
                        }
                    }
                }
                '[' => {}
                c => cleaned.push(c),
            }
        }
        let cleaned = cleaned.trim();
        if !cleaned.is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(cleaned);
        }
    }
    if out.chars().count() <= MAX_SPEAK_CHARS {
        return out;
    }
    let cut: String = out.chars().take(MAX_SPEAK_CHARS).collect();
    match cut.rfind(['.', '!', '?', '।']) {
        Some(i) if i > MAX_SPEAK_CHARS / 2 => {
            let end = i + cut[i..].chars().next().map_or(1, char::len_utf8);
            cut[..end].to_owned()
        }
        _ => cut,
    }
}

#[derive(Deserialize)]
struct RecognitionBody {
    #[serde(rename = "RecognitionStatus")]
    status: String,
    #[serde(rename = "DisplayText", default)]
    text: String,
}

impl AzureSpeech {
    /// What was said in a recording, in `language` (e.g. `bn-IN`). Empty when
    /// nothing was heard.
    ///
    /// # Errors
    /// See [`AiError`].
    pub async fn transcribe(
        &self,
        http: &reqwest::Client,
        language: &str,
        wav: Vec<u8>,
    ) -> Result<String, AiError> {
        let (stt, _) = speech_hosts(&self.endpoint);
        let url = url::Url::parse_with_params(
            &format!("{stt}/speech/recognition/conversation/cognitiveservices/v1"),
            &[("language", language), ("format", "simple")],
        )
        .map_err(|_| AiError::BadResponse)?;
        let res = http
            .post(url)
            .header("Ocp-Apim-Subscription-Key", &self.api_key)
            .header(
                "Content-Type",
                "audio/wav; codecs=audio/pcm; samplerate=16000",
            )
            .header("Accept", "application/json")
            .body(wav)
            .send()
            .await
            .map_err(|e| {
                tracing::warn!(error = %e, "speech provider request failed");
                AiError::Unavailable
            })?;
        let status = res.status();
        if !status.is_success() {
            return Err(error_for(status.as_u16(), None));
        }
        let body: RecognitionBody = res.json().await.map_err(|_| AiError::BadResponse)?;
        match body.status.as_str() {
            "Success" => Ok(body.text),
            "NoMatch" | "InitialSilenceTimeout" | "BabbleTimeout" => Ok(String::new()),
            _ => Err(AiError::Rejected {
                code: "speech_not_recognized".to_owned(),
            }),
        }
    }

    /// `text` read aloud by `voice`, as MP3.
    ///
    /// # Errors
    /// See [`AiError`].
    pub async fn synthesize(
        &self,
        http: &reqwest::Client,
        voice: &str,
        text: &str,
    ) -> Result<Vec<u8>, AiError> {
        let (_, tts) = speech_hosts(&self.endpoint);
        let res = http
            .post(format!("{tts}/cognitiveservices/v1"))
            .header("Ocp-Apim-Subscription-Key", &self.api_key)
            .header("Content-Type", "application/ssml+xml")
            .header(
                "X-Microsoft-OutputFormat",
                "audio-24khz-48kbitrate-mono-mp3",
            )
            .header("User-Agent", "dhabok")
            .body(ssml(voice, text))
            .send()
            .await
            .map_err(|e| {
                tracing::warn!(error = %e, "speech provider request failed");
                AiError::Unavailable
            })?;
        let status = res.status();
        if !status.is_success() {
            return Err(error_for(status.as_u16(), None));
        }
        let audio = res.bytes().await.map_err(|_| AiError::BadResponse)?;
        if audio.is_empty() {
            return Err(AiError::BadResponse);
        }
        Ok(audio.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A WAV header for `samples` 16-bit samples.
    pub(crate) fn wav(rate: u32, channels: u16, samples: u32) -> Vec<u8> {
        let data = samples * 2 * u32::from(channels);
        let mut w = Vec::new();
        w.extend_from_slice(b"RIFF");
        w.extend_from_slice(&(36 + data).to_le_bytes());
        w.extend_from_slice(b"WAVEfmt ");
        w.extend_from_slice(&16u32.to_le_bytes());
        w.extend_from_slice(&1u16.to_le_bytes());
        w.extend_from_slice(&channels.to_le_bytes());
        w.extend_from_slice(&rate.to_le_bytes());
        w.extend_from_slice(&(rate * 2 * u32::from(channels)).to_le_bytes());
        w.extend_from_slice(&(2 * channels).to_le_bytes());
        w.extend_from_slice(&16u16.to_le_bytes());
        w.extend_from_slice(b"data");
        w.extend_from_slice(&data.to_le_bytes());
        w.resize(w.len() + data as usize, 0);
        w
    }

    #[test]
    fn reads_wav_length() {
        assert_eq!(wav_seconds(&wav(16_000, 1, 32_000)), Some(2.0));
        assert_eq!(wav_seconds(&wav(44_100, 1, 100)), None);
        assert_eq!(wav_seconds(&wav(16_000, 2, 100)), None);
        assert_eq!(wav_seconds(b"RIFF....WAVEfmt "), None);
        assert_eq!(wav_seconds(b"not audio"), None);
        // A header claiming more data than sent counts what was sent.
        let mut short = wav(16_000, 1, 16_000);
        short.truncate(44 + 16_000);
        assert_eq!(wav_seconds(&short), Some(0.5));
    }

    #[test]
    fn languages_and_ssml() {
        assert_eq!(language_of("bn-BD-NabanitaNeural"), "bn");
        assert_eq!(language_of("en-US"), "en");
        assert_eq!(locale_of_voice("bn-BD-NabanitaNeural"), "bn-BD");
        assert_eq!(
            ssml("en-US-AvaNeural", "a < b & \"c\""),
            "<speak version='1.0' xml:lang='en-US'><voice name='en-US-AvaNeural'>a &lt; b &amp; &quot;c&quot;</voice></speak>"
        );
    }

    #[test]
    fn makes_text_speakable() {
        assert_eq!(
            speakable("# Plan\n\n- **Call** the [shop](https://x.y)\n```\ncode\n```\nDone."),
            "Plan Call the shop Done."
        );
        let long = "এটি একটি বাক্য। ".repeat(300);
        let s = speakable(&long);
        assert!(s.chars().count() <= MAX_SPEAK_CHARS);
        assert!(s.ends_with('।'));
    }
}
