//! The browser tools: `browser_read` reads a web page in a real browser, so
//! pages built by JavaScript can be read too; `browser_act` also clicks,
//! types and picks on the page (forms, buttons) before reading it.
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
    #[serde(default)]
    steps: Vec<StepReply>,
}

#[derive(Debug, Deserialize)]
struct StepReply {
    #[serde(default)]
    action: String,
    #[serde(default)]
    target: String,
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    error: Option<String>,
}

/// The actions a step may take.
pub const ACTIONS: [&str; 7] = [
    "click", "fill", "select", "check", "uncheck", "press", "wait",
];
/// Keys `press` may send.
pub const KEYS: [&str; 7] = [
    "Enter",
    "Tab",
    "Escape",
    "ArrowDown",
    "ArrowUp",
    "Space",
    "Backspace",
];
/// The most steps in one call.
pub const MAX_STEPS: usize = 20;

/// The JSON schema the model is given for the page actions tool.
#[must_use]
pub fn act_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "url": { "type": "string", "description": "The full https:// address of the page to open first." },
            "steps": {
                "type": "array",
                "minItems": 1,
                "maxItems": MAX_STEPS,
                "description": "What to do on the page, in order. Read the page first to know the labels.",
                "items": {
                    "type": "object",
                    "properties": {
                        "action": { "type": "string", "enum": ACTIONS },
                        "target": { "type": "string", "description": "The field's label or placeholder, the button or link text, or css:<selector>. Not needed for wait." },
                        "value": { "type": "string", "description": "Text to type (fill), option label (select), key (press: one of Enter, Tab, Escape, ArrowDown, ArrowUp, Space, Backspace), or milliseconds up to 5000 (wait)." }
                    },
                    "required": ["action"],
                    "additionalProperties": false
                }
            }
        },
        "required": ["url", "steps"],
        "additionalProperties": false
    })
}

/// The steps from the model's arguments, checked like the worker does.
///
/// # Errors
/// `invalid_arguments`.
pub fn check_steps(raw_args: &str) -> Result<Vec<Value>, &'static str> {
    let args: Value = serde_json::from_str(raw_args).map_err(|_| "invalid_arguments")?;
    let steps = args["steps"].as_array().ok_or("invalid_arguments")?;
    if steps.is_empty() || steps.len() > MAX_STEPS {
        return Err("invalid_arguments");
    }
    steps
        .iter()
        .map(|s| {
            let action = s["action"]
                .as_str()
                .filter(|a| ACTIONS.contains(a))
                .ok_or("invalid_arguments")?;
            let target = s["target"].as_str().unwrap_or("").trim();
            let value = s["value"].as_str();
            if target.chars().count() > 300 || value.is_some_and(|v| v.chars().count() > 2000) {
                return Err("invalid_arguments");
            }
            let fine = match action {
                "press" => value.is_some_and(|v| KEYS.contains(&v)),
                "wait" => value
                    .unwrap_or("1000")
                    .parse::<u32>()
                    .is_ok_and(|ms| ms <= 5000),
                "fill" | "select" => !target.is_empty() && value.is_some(),
                _ => !target.is_empty(),
            };
            if !fine {
                return Err("invalid_arguments");
            }
            Ok(json!({ "action": action, "target": target, "value": value.unwrap_or("") }))
        })
        .collect()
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
    open(http, worker, raw_args, limits, None).await
}

/// Opens a page, runs the model's steps on it (click, fill, select, check,
/// press, wait) and returns what each step did and the page after them.
/// Never fails: problems are described in the outcome.
pub async fn act(
    http: &reqwest::Client,
    worker: Option<&BrowserWorker>,
    raw_args: &str,
    limits: &CallLimits,
) -> CallOutcome {
    match check_steps(raw_args) {
        Ok(steps) => open(http, worker, raw_args, limits, Some(steps)).await,
        Err(code) => failed(
            code,
            Instant::now(),
            "each step needs a known action and its target or value",
        ),
    }
}

async fn open(
    http: &reqwest::Client,
    worker: Option<&BrowserWorker>,
    raw_args: &str,
    limits: &CallLimits,
    steps: Option<Vec<Value>>,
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
    let mut body = json!({
        "url": url.as_str(),
        "allowed_domains": limits.allowed_domains,
        "timeout_ms": u64::try_from(limits.timeout.as_millis()).unwrap_or(10_000),
        "max_chars": limits.max_response_bytes,
    });
    let path = if let Some(steps) = steps {
        body["steps"] = Value::Array(steps);
        "act"
    } else {
        "read"
    };
    let res = http
        .post(format!("{}/{path}", worker.url))
        .bearer_auth(&worker.token)
        .timeout(limits.timeout + SLACK)
        .json(&body)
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
    let mut done = String::new();
    for (i, step) in reply.steps.iter().enumerate() {
        let target: String = step.target.chars().take(80).collect();
        let what = if step.ok {
            "done".to_owned()
        } else {
            match step.error.as_deref() {
                Some("not_found") => "failed: no such element on the page".to_owned(),
                Some("domain_not_allowed") => {
                    "failed: it led to a site that is not allowed".to_owned()
                }
                Some("blocked_address") => "failed: it led to a private network".to_owned(),
                Some("timeout") => "failed: out of time".to_owned(),
                _ => "failed".to_owned(),
            }
        };
        done.push_str(&format!(
            "Step {}: {} {target:?}: {what}\n",
            i + 1,
            step.action
        ));
    }
    let failed_step = reply.steps.iter().any(|s| !s.ok);
    let error = if status >= 400 {
        Some("http_error")
    } else if failed_step {
        Some("step_failed")
    } else {
        None
    };
    if !done.is_empty() {
        done.push('\n');
    }
    let body = format!(
        "{done}Page: {}\nAddress: {}\n\n{text}",
        reply.title, reply.final_url
    );
    CallOutcome {
        response_bytes: u32::try_from(body.len()).unwrap_or(u32::MAX),
        text: if status >= 400 {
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

    #[test]
    fn steps_are_checked() {
        let ok = check_steps(
            r#"{"url":"https://example.com","steps":[{"action":"fill","target":"Email","value":"a@b.c"},{"action":"click","target":"Send"},{"action":"press","value":"Enter"},{"action":"wait"}]}"#,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(ok.len(), 4);
        assert_eq!(ok[3]["value"], "");
        for bad in [
            r#"{"steps":[]}"#,
            r#"{"steps":[{"action":"eval","target":"x"}]}"#,
            r#"{"steps":[{"action":"click"}]}"#,
            r#"{"steps":[{"action":"fill","target":"Email"}]}"#,
            r#"{"steps":[{"action":"press","value":"F12"}]}"#,
            r#"{"steps":[{"action":"wait","value":"9000"}]}"#,
            r#"{"url":"x"}"#,
        ] {
            assert_eq!(check_steps(bad), Err("invalid_arguments"), "{bad}");
        }
        assert_eq!(act_schema()["properties"]["steps"]["maxItems"], 20);
    }
}
