//! Web tools (roadmap step 8, part A): requests an agent's model may ask
//! the server to make.
//!
//! A tool has parameters and an address template (`https://host/path` with
//! `{param}` for parameters in the path). Path parameters are encoded into
//! the path; the rest go in the query (GET) or a JSON body (POST).
//!
//! Every call is checked before it is made:
//! - HTTPS only (and `http://127.0.0.1` in tests);
//! - the host must be on the platform's allowed domains;
//! - the host must resolve to public addresses only — the address that was
//!   checked is the one connected to, so a name can't be switched to an
//!   internal address in between; redirects are not followed;
//! - the wait and the size of the answer read are limited.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::{Duration, Instant};

use futures_util::StreamExt as _;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use url::Url;

use crate::endpoint::EndpointPolicy;

/// Longest parameter name.
const PARAM_NAME_MAX: usize = 32;
/// Most parameters on one tool.
pub const MAX_PARAMS: usize = 20;
/// Longest value of one argument.
const ARG_MAX: usize = 2000;

/// A parameter the model fills in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParamSpec {
    /// Lower case, digits and `_`.
    pub name: String,
    /// `string`, `number`, `integer` or `boolean`.
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub required: bool,
}

/// What a call needs to know about its tool.
#[derive(Clone, Debug)]
pub struct ToolDef {
    pub key: String,
    /// `GET` or `POST`.
    pub method: String,
    pub url_template: String,
    pub params: Vec<ParamSpec>,
    /// Header name and its (opened) secret value.
    pub secret: Option<(String, String)>,
    /// For a tool on an MCP server: its name there and its input schema.
    pub mcp: Option<McpTool>,
}

/// A tool an MCP server offers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct McpTool {
    /// Its name on the server.
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// The JSON schema of its arguments, given to the model as is.
    pub input_schema: Value,
}

/// The platform's limits for calls.
#[derive(Clone, Debug)]
pub struct CallLimits {
    pub allowed_domains: Vec<String>,
    pub timeout: Duration,
    pub max_response_bytes: usize,
    pub policy: EndpointPolicy,
}

/// How a call went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallOutcome {
    /// What the model is told: the answer text, or what went wrong.
    pub text: String,
    /// `None` when it worked.
    pub error: Option<&'static str>,
    pub http_status: Option<u16>,
    pub latency_ms: u32,
    pub response_bytes: u32,
}

fn valid_param_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= PARAM_NAME_MAX
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// The `{name}` placeholders in a template, in order.
fn placeholders(template: &str) -> Result<Vec<String>, ()> {
    let mut out = Vec::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let after = &rest[start + 1..];
        let end = after.find('}').ok_or(())?;
        let name = &after[..end];
        if !valid_param_name(name) {
            return Err(());
        }
        out.push(name.to_owned());
        rest = &after[end + 1..];
    }
    if rest.contains('}') {
        return Err(());
    }
    Ok(out)
}

/// Whether `host` is one of `domains` or below one of them.
#[must_use]
pub fn host_allowed(host: &str, domains: &[String]) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    domains.iter().any(|d| {
        let d = d.trim().trim_end_matches('.').to_ascii_lowercase();
        !d.is_empty() && (host == d || host.ends_with(&format!(".{d}")))
    })
}

/// Checks a domain for the allowed list: a host name, lower case.
#[must_use]
pub fn valid_domain(domain: &str) -> bool {
    let d = domain.trim();
    !d.is_empty()
        && d.len() <= 253
        && d.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        })
}

/// Why a tool's setup is refused, as the field to fix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupError {
    Parameters,
    Url,
}

/// Checks a tool's parameters and address template.
///
/// # Errors
/// Which part is wrong.
pub fn check_setup(
    template: &str,
    params: &[ParamSpec],
    policy: EndpointPolicy,
) -> Result<(), SetupError> {
    if params.len() > MAX_PARAMS {
        return Err(SetupError::Parameters);
    }
    let mut seen = std::collections::HashSet::new();
    for p in params {
        if !valid_param_name(&p.name)
            || !matches!(p.kind.as_str(), "string" | "number" | "integer" | "boolean")
            || p.description.chars().count() > 500
            || !seen.insert(p.name.as_str())
        {
            return Err(SetupError::Parameters);
        }
    }
    let names = placeholders(template).map_err(|()| SetupError::Url)?;
    if names
        .iter()
        .any(|n| !params.iter().any(|p| &p.name == n && p.required))
    {
        // Every path parameter must be declared, and required.
        return Err(SetupError::Url);
    }
    let mut sample = template.to_owned();
    for n in &names {
        sample = sample.replace(&format!("{{{n}}}"), "x");
    }
    let url = Url::parse(sample.trim()).map_err(|_| SetupError::Url)?;
    if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
        return Err(SetupError::Url);
    }
    let host = url.host_str().ok_or(SetupError::Url)?;
    let ok = match url.scheme() {
        "https" => host.parse::<IpAddr>().is_err() || policy == EndpointPolicy::AllowLocalForTests,
        "http" => policy == EndpointPolicy::AllowLocalForTests && host == "127.0.0.1",
        _ => false,
    };
    if !ok {
        return Err(SetupError::Url);
    }
    Ok(())
}

/// The JSON schema the model is given for a tool: an MCP tool's own, else
/// one made from its parameters.
#[must_use]
pub fn tool_schema(def: &ToolDef) -> Value {
    def.mcp
        .as_ref()
        .map_or_else(|| schema(&def.params), |m| m.input_schema.clone())
}

/// The JSON schema the model is given for a tool's parameters.
#[must_use]
pub fn schema(params: &[ParamSpec]) -> Value {
    let mut props = Map::new();
    for p in params {
        props.insert(
            p.name.clone(),
            json!({ "type": p.kind, "description": p.description }),
        );
    }
    let required: Vec<&str> = params
        .iter()
        .filter(|p| p.required)
        .map(|p| p.name.as_str())
        .collect();
    json!({ "type": "object", "properties": props, "required": required, "additionalProperties": false })
}

/// Checks the model's arguments: required ones present, each of its type,
/// unknown ones dropped. Values are returned as text for the address.
fn check_args(params: &[ParamSpec], raw: &str) -> Result<Vec<(String, Value)>, ()> {
    let args: Value = if raw.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str(raw).map_err(|_| ())?
    };
    let obj = args.as_object().ok_or(())?;
    let mut out = Vec::new();
    for p in params {
        match obj.get(&p.name) {
            None | Some(Value::Null) => {
                if p.required {
                    return Err(());
                }
            }
            Some(v) => {
                let ok = match p.kind.as_str() {
                    "string" => v.as_str().is_some_and(|s| s.chars().count() <= ARG_MAX),
                    "number" => v.is_number(),
                    "integer" => v.is_i64() || v.is_u64(),
                    "boolean" => v.is_boolean(),
                    _ => false,
                };
                if !ok {
                    return Err(());
                }
                out.push((p.name.clone(), v.clone()));
            }
        }
    }
    Ok(out)
}

fn as_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// The request for a call: method, address and (POST) body.
///
/// # Errors
/// `invalid_arguments` when the model's arguments don't fit the tool.
pub fn build_request(def: &ToolDef, raw_args: &str) -> Result<(Url, Option<Value>), &'static str> {
    let args = check_args(&def.params, raw_args).map_err(|()| "invalid_arguments")?;
    let in_path = placeholders(&def.url_template).map_err(|()| "invalid_arguments")?;
    let mut address = def.url_template.clone();
    for name in &in_path {
        let value = args
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| as_text(v))
            .ok_or("invalid_arguments")?;
        let encoded: String = url::form_urlencoded::byte_serialize(value.as_bytes())
            .collect::<String>()
            .replace('+', "%20");
        address = address.replace(&format!("{{{name}}}"), &encoded);
    }
    let mut url = Url::parse(&address).map_err(|_| "invalid_arguments")?;
    let rest: Vec<&(String, Value)> = args.iter().filter(|(n, _)| !in_path.contains(n)).collect();
    if def.method == "GET" {
        if !rest.is_empty() {
            let mut q = url.query_pairs_mut();
            for (n, v) in &rest {
                q.append_pair(n, &as_text(v));
            }
        }
        Ok((url, None))
    } else {
        let body: Map<String, Value> = rest.into_iter().cloned().collect();
        url.set_fragment(None);
        Ok((url, Some(Value::Object(body))))
    }
}

/// Whether an address is on the public internet.
#[must_use]
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => public_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return public_v4(v4);
            }
            let s = v6.segments();
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00 // unique local
                || (s[0] & 0xffc0) == 0xfe80 // link-local
                || (s[0] == 0x2001 && s[1] == 0x0db8) // documentation
                || (s[0] == 0x0064 && s[1] == 0xff9b)) // NAT64
                && v6 != Ipv6Addr::LOCALHOST
        }
    }
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || o[0] == 0
        || (o[0] == 100 && (o[1] & 0xc0) == 64) // shared address space
        || (o[0] == 192 && o[1] == 0 && o[2] == 0) // IETF protocol assignments
        || (o[0] == 198 && (o[1] & 0xfe) == 18) // benchmarking
        || o[0] >= 240)
}

pub(crate) fn failed(code: &'static str, started: Instant, text: &str) -> CallOutcome {
    CallOutcome {
        text: format!("The tool failed: {text}."),
        error: Some(code),
        http_status: None,
        latency_ms: millis(started),
        response_bytes: 0,
    }
}

pub(crate) fn millis(started: Instant) -> u32 {
    u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX)
}

/// A client that connects only to the checked public addresses of `url`'s
/// host: HTTPS (or `http://127.0.0.1` in tests), an allowed domain, no
/// redirects, the platform's wait.
///
/// # Errors
/// A short code and what to tell the model.
pub async fn pinned_client(
    url: &Url,
    limits: &CallLimits,
) -> Result<reqwest::Client, (&'static str, &'static str)> {
    let Some(host) = url.host_str().map(str::to_owned) else {
        return Err(("invalid_address", "the address is not valid"));
    };
    let local_test = limits.policy == EndpointPolicy::AllowLocalForTests;
    let scheme_ok = match url.scheme() {
        "https" => true,
        "http" => local_test && host == "127.0.0.1",
        _ => false,
    };
    if !scheme_ok || !url.username().is_empty() || url.password().is_some() {
        return Err(("invalid_address", "the address is not allowed"));
    }
    if !host_allowed(&host, &limits.allowed_domains) {
        return Err(("domain_not_allowed", "this site is not on the allowed list"));
    }
    let port = url.port_or_known_default().unwrap_or(443);
    let addrs: Vec<SocketAddr> = match tokio::time::timeout(
        limits.timeout,
        tokio::net::lookup_host((host.as_str(), port)),
    )
    .await
    {
        Ok(Ok(a)) => a.collect(),
        _ => return Err(("unreachable", "the site could not be found")),
    };
    let allowed_ip = |ip: IpAddr| is_public(ip) || (local_test && ip.is_loopback());
    if addrs.is_empty() || addrs.iter().any(|a| !allowed_ip(a.ip())) {
        return Err(("blocked_address", "the site points to a private network"));
    }
    // Connect only to the addresses that were checked.
    reqwest::Client::builder()
        .resolve_to_addrs(&host, &addrs)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(limits.timeout)
        .https_only(!local_test)
        .user_agent("DhabokAI-Tools/1.0")
        .build()
        .map_err(|_| ("unreachable", "the request could not be prepared"))
}

/// Makes one call for the model. Never fails: problems are described in the
/// outcome, so the model can tell the person.
pub async fn call(def: &ToolDef, raw_args: &str, limits: &CallLimits) -> CallOutcome {
    let started = Instant::now();
    let (url, body) = match build_request(def, raw_args) {
        Ok(r) => r,
        Err(code) => return failed(code, started, "the arguments don't fit the tool"),
    };
    let client = match pinned_client(&url, limits).await {
        Ok(c) => c,
        Err((code, text)) => return failed(code, started, text),
    };
    let mut req = if def.method == "POST" {
        client.post(url).json(&body.unwrap_or_else(|| json!({})))
    } else {
        client.get(url)
    };
    req = req.header("accept", "application/json, text/plain;q=0.9, */*;q=0.5");
    if let Some((name, value)) = &def.secret {
        req = req.header(name.as_str(), value.as_str());
    }
    let res = match req.send().await {
        Ok(r) => r,
        Err(e) if e.is_timeout() => return failed("timeout", started, "the site took too long"),
        Err(_) => return failed("unreachable", started, "the site could not be reached"),
    };
    let status = res.status().as_u16();
    let mut stream = res.bytes_stream();
    let mut bytes: Vec<u8> = Vec::new();
    let mut cut = false;
    loop {
        match tokio::time::timeout(limits.timeout, stream.next()).await {
            Ok(Some(Ok(chunk))) => {
                let room = limits.max_response_bytes.saturating_sub(bytes.len());
                if chunk.len() > room {
                    bytes.extend_from_slice(&chunk[..room]);
                    cut = true;
                    break;
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Ok(Some(Err(_))) | Err(_) => {
                return failed("timeout", started, "the answer stopped part-way");
            }
        }
    }
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if cut {
        text.push_str("\n[The answer was cut short.]");
    }
    let error = (status >= 400).then_some("http_error");
    CallOutcome {
        text: if error.is_some() {
            format!("The site answered with HTTP {status}: {text}")
        } else {
            text
        },
        error,
        http_status: Some(status),
        latency_ms: millis(started),
        response_bytes: u32::try_from(bytes.len()).unwrap_or(u32::MAX),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(name: &str, kind: &str, required: bool) -> ParamSpec {
        ParamSpec {
            name: name.into(),
            kind: kind.into(),
            description: String::new(),
            required,
        }
    }

    fn def(method: &str, template: &str, params: Vec<ParamSpec>) -> ToolDef {
        ToolDef {
            key: "t".into(),
            method: method.into(),
            url_template: template.into(),
            params,
            secret: None,
            mcp: None,
        }
    }

    #[test]
    fn setups_are_checked() {
        let strict = EndpointPolicy::Strict;
        let city = vec![p("city", "string", true)];
        assert!(check_setup("https://api.example.com/w/{city}", &city, strict).is_ok());
        assert_eq!(
            check_setup("https://api.example.com/w/{town}", &city, strict),
            Err(SetupError::Url)
        );
        assert_eq!(
            check_setup("http://api.example.com/", &[], strict),
            Err(SetupError::Url)
        );
        assert_eq!(
            check_setup("https://10.0.0.1/", &[], strict),
            Err(SetupError::Url)
        );
        assert_eq!(
            check_setup("https://u:p@api.example.com/", &[], strict),
            Err(SetupError::Url)
        );
        assert_eq!(
            check_setup(
                "https://api.example.com/",
                &[p("Bad", "string", false)],
                strict
            ),
            Err(SetupError::Parameters)
        );
        assert_eq!(
            check_setup(
                "https://api.example.com/",
                &[p("a", "object", false)],
                strict
            ),
            Err(SetupError::Parameters)
        );
        assert!(
            check_setup(
                "http://127.0.0.1:9/x",
                &[],
                EndpointPolicy::AllowLocalForTests
            )
            .is_ok()
        );
    }

    #[test]
    fn requests_are_built_from_arguments() {
        let d = def(
            "GET",
            "https://api.example.com/w/{city}",
            vec![p("city", "string", true), p("days", "integer", false)],
        );
        let (url, body) = build_request(&d, r#"{"city": "Dhaka / BD", "days": 3, "x": 1}"#)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            url.as_str(),
            "https://api.example.com/w/Dhaka%20%2F%20BD?days=3"
        );
        assert!(body.is_none());
        assert_eq!(
            build_request(&d, r#"{"days": 3}"#),
            Err("invalid_arguments")
        );
        assert_eq!(
            build_request(&d, r#"{"city": 5}"#),
            Err("invalid_arguments")
        );
        assert_eq!(build_request(&d, "not json"), Err("invalid_arguments"));
        let post = def(
            "POST",
            "https://api.example.com/q",
            vec![p("q", "string", true)],
        );
        let (_, body) = build_request(&post, r#"{"q": "hi"}"#).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(body, Some(json!({ "q": "hi" })));
    }

    #[test]
    fn domains_and_addresses() {
        let allowed = vec!["example.com".to_owned()];
        assert!(host_allowed("api.example.com", &allowed));
        assert!(host_allowed("example.com", &allowed));
        assert!(!host_allowed("evilexample.com", &allowed));
        assert!(!host_allowed("example.com.evil.net", &allowed));
        assert!(valid_domain("api.example.com"));
        assert!(!valid_domain("Example.com"));
        assert!(!valid_domain("https://example.com"));
        for bad in [
            "10.1.2.3",
            "127.0.0.1",
            "169.254.169.254",
            "192.168.1.1",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:10.0.0.1",
        ] {
            assert!(
                !is_public(bad.parse().unwrap_or_else(|e| panic!("{e}"))),
                "{bad}"
            );
        }
        for good in ["8.8.8.8", "1.1.1.1", "2606:4700:4700::1111"] {
            assert!(
                is_public(good.parse().unwrap_or_else(|e| panic!("{e}"))),
                "{good}"
            );
        }
    }

    #[test]
    fn schema_lists_parameters() {
        let s = schema(&[p("city", "string", true), p("days", "integer", false)]);
        assert_eq!(s["properties"]["days"]["type"], "integer");
        assert_eq!(s["required"], json!(["city"]));
    }
}
