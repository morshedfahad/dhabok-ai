//! The browser tool (roadmap step 8, part C): reads a web page in a real
//! browser, so pages built by JavaScript can be read too.
//!
//! The browser runs in its own container (`apps/browser`), reachable only
//! by the API and worker, with a shared token. This side checks the address
//! first (HTTPS, an allowed domain); the browser checks every request the
//! page makes again (allowed domains for pages and frames, public addresses
//! only for everything) and returns the page's title and text.

use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::tools::{CallLimits, CallOutcome, host_allowed};

/// Where the browser worker is.
#[derive(Clone)]
pub struct BrowserWorker {
    /// For example `http://browser:8090`.
    pub url: String,
    pub token: String,
}

impl std::fmt::Debug for BrowserWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrowserWorker")
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

/// Extra time the worker gets on top of the page's own time limit.
const SLACK: Duration = Duration::from_secs(5);

#[derive(Debug, Deserialize)]
struct WorkerReply {
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    status: Option<u16>,
    #[serde(default)]
    final_url: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    truncated: bool,
}

fn failed(code: &'static str, started: Instant, text: &str) -> CallOutcome {
    CallOutcome {
        text: format!("The tool failed: {text}."),
        error: Some(code),
        http_status: None,
        latency_ms: u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX),
        response_bytes: 0,
    }
}

/// The page address from the model's arguments, checked.
///
/// # Errors
/// `invalid_arguments`, `invalid_address` or `domain_not_allowed`.
pub fn check_address(raw_args: &str, allowed: &[String]) -> Result<url::Url, &'static str> {
    let args: Value = serde_json::from_str(raw_args).map_err(|_| "invalid_arguments")?;
    let raw = args["url"]
        .as_str()
        .map(str::trim)
        .filter(|u| !u.is_empty() && u.len() <= 2000)
        .ok_or("invalid_arguments")?;
    let url = url::Url::parse(raw).map_err(|_| "invalid_address")?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return Err("invalid_address");
    }
    let host = url.host_str().ok_or("invalid_address")?;
    if host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[') {
        return Err("invalid_address");
    }
    if !host_allowed(host, allowed) {
        return Err("domain_not_allowed");
    }
    Ok(url)
}

/// Reads a page for the model. Never fails: problems are described in the
/// outcome.
pub async fn read(
    http: &reqwest::Client,
    worker: Option<&BrowserWorker>,
    raw_args: &str,
    limits: &CallLimits,
) -> CallOutcome {
    let started = Instant::now();
    let url = match check_address(raw_args, &limits.allowed_domains) {
        Ok(u) => u,
        Err("domain_not_allowed") => {
            return failed(
                "domain_not_allowed",
                started,
                "this site is not on the allowed list",
            );
        }
        Err(code) => return failed(code, started, "the address must be an https:// web page"),
    };
    let Some(worker) = worker else {
        return failed(
            "browser_unavailable",
            started,
            "the browser is not available",
        );
    };
    let res = http
        .post(format!("{}/read", worker.url))
        .bearer_auth(&worker.token)
        .timeout(limits.timeout + SLACK)
        .json(&json!({
            "url": url.as_str(),
            "allowed_domains": limits.allowed_domains,
            "timeout_ms": u64::try_from(limits.timeout.as_millis()).unwrap_or(10_000),
            "max_chars": limits.max_response_bytes,
        }))
        .send()
        .await;
    let res = match res {
        Ok(r) => r,
        Err(e) if e.is_timeout() => return failed("timeout", started, "the page took too long"),
        Err(_) => {
            return failed(
                "browser_unavailable",
                started,
                "the browser is not available",
            );
        }
    };
    if res.status() == reqwest::StatusCode::SERVICE_UNAVAILABLE {
        return failed(
            "browser_busy",
            started,
            "the browser is busy; try again shortly",
        );
    }
    if !res.status().is_success() {
        return failed(
            "browser_unavailable",
            started,
            "the browser is not available",
        );
    }
    let Ok(reply) = res.json::<WorkerReply>().await else {
        return failed("browser_unavailable", started, "the browser gave no answer");
    };
    let latency_ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
    if let Some(code) = reply.error {
        let (code, text): (&'static str, &str) = match code.as_str() {
            "domain_not_allowed" => (
                "domain_not_allowed",
                "the page went to a site that is not on the allowed list",
            ),
            "blocked_address" => ("blocked_address", "the site points to a private network"),
            "timeout" => ("timeout", "the page took too long"),
            _ => ("unreachable", "the page could not be opened"),
        };
        let mut out = failed(code, started, text);
        out.http_status = reply.status;
        return out;
    }
    let mut text: String = reply.text.chars().take(limits.max_response_bytes).collect();
    if reply.truncated || reply.text.chars().count() > limits.max_response_bytes {
        text.push_str("\n[The page was cut short.]");
    }
    let status = reply.status.unwrap_or(200);
    let error = (status >= 400).then_some("http_error");
    let body = format!(
        "Page: {}\nAddress: {}\n\n{text}",
        reply.title, reply.final_url
    );
    CallOutcome {
        response_bytes: u32::try_from(body.len()).unwrap_or(u32::MAX),
        text: if error.is_some() {
            format!("The site answered with HTTP {status}.\n{body}")
        } else {
            body
        },
        error,
        http_status: Some(status),
        latency_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_checked() {
        let allowed = vec!["example.com".to_owned()];
        assert!(check_address(r#"{"url": "https://www.example.com/a?b=1"}"#, &allowed).is_ok());
        assert_eq!(
            check_address(r#"{"url": "http://example.com/"}"#, &allowed),
            Err("invalid_address")
        );
        assert_eq!(
            check_address(r#"{"url": "https://8.8.8.8/"}"#, &allowed),
            Err("invalid_address")
        );
        assert_eq!(
            check_address(r#"{"url": "https://u:p@example.com/"}"#, &allowed),
            Err("invalid_address")
        );
        assert_eq!(
            check_address(r#"{"url": "https://other.org/"}"#, &allowed),
            Err("domain_not_allowed")
        );
        assert_eq!(
            check_address(r#"{"page": "x"}"#, &allowed),
            Err("invalid_arguments")
        );
    }
}
