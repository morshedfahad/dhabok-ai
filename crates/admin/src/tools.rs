//! Web tools, as platform staff set them up (roadmap step 8, part A).
//!
//! A tool is a web request an agent's model may ask for: a key the model
//! calls it by, what it does, its parameters and its address. An optional
//! secret header (an API key) is sealed with the master key, bound to the
//! tool, and never returned. The `tools` setting holds the allowed domains
//! and the limits for every call. Needs `admin.ai.read` to see,
//! `admin.ai.manage` to change; changes are audited (never the secret).

use std::time::Duration;

use ai::endpoint::EndpointPolicy;
use ai::tools::{CallLimits, McpTool, ParamSpec, SetupError, ToolDef, check_setup, valid_domain};
use infrastructure::crypto::SecretBox;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Postgres, Row as _, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::RequestMeta;
use crate::access::{AdminPermission, PlatformAccess};
use crate::audit::{self, Actor};
use crate::error::AdminError;
use crate::modules::{Localized, check_localized, localized};

const SETTING: &str = "tools";

fn secret_context(id: Uuid) -> String {
    format!("tool_secret:{id}")
}

fn invalid(field: &'static str) -> AdminError {
    AdminError::Validation {
        field,
        code: "invalid",
    }
}

/// A tool, as staff see it (never the secret itself).
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ToolView {
    pub id: Uuid,
    pub key: String,
    /// `http`, or a built-in Google tool (`google_calendar_events`, …) whose
    /// key, address and parameters are fixed.
    pub kind: String,
    #[schema(value_type = Object)]
    pub name: Localized,
    /// Shown to customers.
    #[schema(value_type = Object)]
    pub summary: Localized,
    /// Told to the model.
    pub description: String,
    /// `GET` or `POST`.
    pub method: String,
    pub url_template: String,
    #[schema(value_type = Vec<Object>)]
    pub parameters: Vec<ParamSpec>,
    pub secret_header: Option<String>,
    pub has_secret: bool,
    pub enabled: bool,
    /// An agent working on a goal's task asks a person before each call.
    pub requires_approval: bool,
    pub sort_order: i32,
    /// For a tool on an MCP server: its name there.
    pub mcp_tool: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// A new tool, or changes to one.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct ToolInput {
    /// What the model calls it by: lower case, digits and `_`.
    pub key: String,
    #[schema(value_type = Object)]
    pub name: Localized,
    #[serde(default)]
    #[schema(value_type = Object)]
    pub summary: Localized,
    pub description: String,
    pub method: String,
    pub url_template: String,
    #[serde(default)]
    #[schema(value_type = Vec<Object>)]
    pub parameters: Vec<ParamSpec>,
    /// A header to send a secret in, such as `X-Api-Key`; empty for none.
    #[serde(default)]
    pub secret_header: Option<String>,
    /// The secret. On changes, leave empty to keep the saved one.
    #[serde(default)]
    pub secret_value: Option<String>,
    #[serde(default)]
    pub enabled: bool,
    /// An agent working on a goal's task asks a person before each call.
    #[serde(default)]
    pub requires_approval: bool,
    #[serde(default)]
    pub sort_order: i32,
}

/// The `tools` setting.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct ToolSettings {
    /// Domains tools may reach (a domain also allows the names below it).
    pub allowed_domains: Vec<String>,
    /// Tool calls one answer may make, 1 to 20.
    pub max_calls_per_answer: i64,
    /// Longest wait for a site, 1 to 60 seconds.
    pub timeout_seconds: i64,
    /// Largest answer read from a site, 1 to 1024 KB.
    pub max_response_kb: i64,
}

impl Default for ToolSettings {
    fn default() -> Self {
        Self {
            allowed_domains: Vec::new(),
            max_calls_per_answer: 5,
            timeout_seconds: 10,
            max_response_kb: 64,
        }
    }
}

struct Checked {
    key: String,
    name: Localized,
    summary: Localized,
    description: String,
    secret_header: Option<String>,
}

fn check_key(key: &str) -> Result<String, AdminError> {
    let key = key.trim();
    let mut chars = key.chars();
    let ok = key.len() <= 48
        && chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
    if ok {
        Ok(key.to_owned())
    } else {
        Err(invalid("key"))
    }
}

fn check_header(h: Option<&str>) -> Result<Option<String>, AdminError> {
    let Some(h) = h.map(str::trim).filter(|h| !h.is_empty()) else {
        return Ok(None);
    };
    let lower = h.to_ascii_lowercase();
    // Headers the server sets itself.
    let reserved = [
        "host",
        "content-length",
        "content-type",
        "accept",
        "user-agent",
        "connection",
        "transfer-encoding",
    ];
    if h.len() > 64
        || !h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        || reserved.contains(&lower.as_str())
    {
        return Err(invalid("secret_header"));
    }
    Ok(Some(h.to_owned()))
}

async fn check(
    conn: &mut PgConnection,
    input: &ToolInput,
    policy: EndpointPolicy,
) -> Result<Checked, AdminError> {
    let key = check_key(&input.key)?;
    let name = check_localized(conn, "name", &input.name, 80, true).await?;
    let summary = check_localized(conn, "summary", &input.summary, 400, false).await?;
    let description = input.description.trim();
    if description.is_empty()
        || description.chars().count() > 1000
        || description
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err(invalid("description"));
    }
    if !matches!(input.method.as_str(), "GET" | "POST") {
        return Err(invalid("method"));
    }
    check_setup(input.url_template.trim(), &input.parameters, policy).map_err(|e| match e {
        SetupError::Parameters => invalid("parameters"),
        SetupError::Url => invalid("url_template"),
    })?;
    Ok(Checked {
        key,
        name,
        summary,
        description: description.to_owned(),
        secret_header: check_header(input.secret_header.as_deref())?,
    })
}

const SELECT: &str =
    "SELECT id, key, kind, name, summary, description, method, url_template, parameters,
        secret_header, secret_sealed IS NOT NULL AS has_secret, enabled, requires_approval, sort_order,
        mcp_tool, updated_at
   FROM tools ";

fn view(r: &PgRow) -> Result<ToolView, sqlx::Error> {
    let params: sqlx::types::Json<Vec<ParamSpec>> = r.try_get("parameters")?;
    Ok(ToolView {
        id: r.try_get("id")?,
        key: r.try_get("key")?,
        kind: r.try_get("kind")?,
        name: localized(r.try_get("name")?),
        summary: localized(r.try_get("summary")?),
        description: r.try_get("description")?,
        method: r.try_get("method")?,
        url_template: r.try_get("url_template")?,
        parameters: params.0,
        secret_header: r.try_get("secret_header")?,
        has_secret: r.try_get("has_secret")?,
        enabled: r.try_get("enabled")?,
        requires_approval: r.try_get("requires_approval")?,
        sort_order: r.try_get("sort_order")?,
        mcp_tool: r.try_get("mcp_tool")?,
        updated_at: r.try_get("updated_at")?,
    })
}

/// Every tool, in order.
///
/// # Errors
/// `Forbidden` without `admin.ai.read`; database errors.
pub async fn list(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<Vec<ToolView>, AdminError> {
    access.require(AdminPermission::AiRead)?;
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{SELECT} ORDER BY sort_order, key"
    )))
    .fetch_all(conn)
    .await?;
    Ok(rows.iter().map(view).collect::<Result<_, _>>()?)
}

/// One tool.
///
/// # Errors
/// `Forbidden`, `NotFound`; database errors.
pub async fn get(
    conn: &mut PgConnection,
    access: &PlatformAccess,
    id: Uuid,
) -> Result<ToolView, AdminError> {
    access.require(AdminPermission::AiRead)?;
    let row = sqlx::query(sqlx::AssertSqlSafe(format!("{SELECT} WHERE id = $1")))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(AdminError::NotFound)?;
    Ok(view(&row)?)
}

fn seal_secret(
    secrets: &SecretBox,
    id: Uuid,
    value: Option<&str>,
) -> Result<Option<Vec<u8>>, AdminError> {
    let Some(v) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    if v.len() > 4096 || v.chars().any(char::is_control) {
        return Err(invalid("secret_value"));
    }
    secrets
        .seal(v.as_bytes(), &secret_context(id))
        .map(Some)
        .map_err(|_| invalid("secret_value"))
}

/// Adds a tool.
///
/// # Errors
/// `Forbidden` without `admin.ai.manage`; `Validation`;
/// `Conflict("tool_exists")` for a key already used; database errors.
pub async fn create(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    secrets: &SecretBox,
    policy: EndpointPolicy,
    input: &ToolInput,
    meta: &RequestMeta,
) -> Result<Uuid, AdminError> {
    access.require(AdminPermission::AiManage)?;
    let c = check(tx, input, policy).await?;
    let id = Uuid::now_v7();
    let sealed = seal_secret(secrets, id, input.secret_value.as_deref())?;
    if c.secret_header.is_some() != sealed.is_some() {
        return Err(invalid("secret_value"));
    }
    let inserted = sqlx::query(
        "INSERT INTO tools (id, key, name, summary, description, method, url_template, parameters,
                            secret_header, secret_sealed, enabled, sort_order, updated_by,
                            requires_approval)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)
         ON CONFLICT (key) DO NOTHING",
    )
    .bind(id)
    .bind(&c.key)
    .bind(json!(c.name))
    .bind(json!(c.summary))
    .bind(&c.description)
    .bind(&input.method)
    .bind(input.url_template.trim())
    .bind(json!(input.parameters))
    .bind(&c.secret_header)
    .bind(sealed)
    .bind(input.enabled)
    .bind(input.sort_order)
    .bind(access.user_id)
    .bind(input.requires_approval)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if inserted == 0 {
        return Err(AdminError::Conflict("tool_exists"));
    }
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "tool.created",
        ("tool", &id.to_string()),
        json!({
            "key": c.key, "method": input.method, "url_template": input.url_template.trim(),
            "secret": c.secret_header.is_some(), "enabled": input.enabled,
            "requires_approval": input.requires_approval,
        }),
        meta,
    )
    .await?;
    Ok(id)
}

/// Changes a tool. An empty secret keeps the saved one; no header removes it.
///
/// # Errors
/// As [`create`], plus `NotFound`.
pub async fn update(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    secrets: &SecretBox,
    policy: EndpointPolicy,
    id: Uuid,
    input: &ToolInput,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::AiManage)?;
    let before: Option<(String, bool, Option<String>, String)> = sqlx::query_as(
        "SELECT key, enabled, secret_header, kind FROM tools WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?;
    let (old_key, was_enabled, had_header, kind) = before.ok_or(AdminError::NotFound)?;
    if kind != "http" {
        return update_builtin(tx, access, id, &old_key, was_enabled, input, meta).await;
    }
    let c = check(tx, input, policy).await?;
    let sealed = seal_secret(secrets, id, input.secret_value.as_deref())?;
    // A new header needs its secret; dropping the header drops the secret.
    if c.secret_header.is_some() && sealed.is_none() && had_header.is_none() {
        return Err(invalid("secret_value"));
    }
    let clash: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tools WHERE key = $1 AND id <> $2)")
            .bind(&c.key)
            .bind(id)
            .fetch_one(&mut **tx)
            .await?;
    if clash {
        return Err(AdminError::Conflict("tool_exists"));
    }
    sqlx::query(
        "UPDATE tools SET key = $2, name = $3, summary = $4, description = $5, method = $6,
                url_template = $7, parameters = $8, secret_header = $9,
                secret_sealed = CASE WHEN $9::text IS NULL THEN NULL ELSE COALESCE($10, secret_sealed) END,
                enabled = $11, sort_order = $12, updated_at = now(), updated_by = $13,
                requires_approval = $14
          WHERE id = $1",
    )
    .bind(id)
    .bind(&c.key)
    .bind(json!(c.name))
    .bind(json!(c.summary))
    .bind(&c.description)
    .bind(&input.method)
    .bind(input.url_template.trim())
    .bind(json!(input.parameters))
    .bind(&c.secret_header)
    .bind(&sealed)
    .bind(input.enabled)
    .bind(input.sort_order)
    .bind(access.user_id)
    .bind(input.requires_approval)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "tool.updated",
        ("tool", &id.to_string()),
        json!({
            "requires_approval": input.requires_approval,
            "key": { "from": old_key, "to": c.key }, "url_template": input.url_template.trim(),
            "secret_changed": sealed.is_some(), "secret": c.secret_header.is_some(),
            "enabled": { "from": was_enabled, "to": input.enabled },
        }),
        meta,
    )
    .await?;
    Ok(())
}

/// A built-in tool: only its names, description, order and switch change.
async fn update_builtin(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    id: Uuid,
    key: &str,
    was_enabled: bool,
    input: &ToolInput,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    let name = check_localized(tx, "name", &input.name, 80, true).await?;
    let summary = check_localized(tx, "summary", &input.summary, 400, false).await?;
    let description = input.description.trim();
    if description.is_empty() || description.chars().count() > 1000 {
        return Err(invalid("description"));
    }
    sqlx::query(
        "UPDATE tools SET name = $2, summary = $3, description = $4, enabled = $5, sort_order = $6,
                updated_at = now(), updated_by = $7, requires_approval = $8
          WHERE id = $1",
    )
    .bind(id)
    .bind(json!(name))
    .bind(json!(summary))
    .bind(description)
    .bind(input.enabled)
    .bind(input.sort_order)
    .bind(access.user_id)
    .bind(input.requires_approval)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "tool.updated",
        ("tool", &id.to_string()),
        json!({
            "key": key, "enabled": { "from": was_enabled, "to": input.enabled },
            "requires_approval": input.requires_approval,
        }),
        meta,
    )
    .await?;
    Ok(())
}

async fn read_settings(conn: &mut PgConnection) -> Result<ToolSettings, AdminError> {
    let value: Option<serde_json::Value> =
        sqlx::query_scalar("SELECT value FROM platform_settings WHERE key = $1")
            .bind(SETTING)
            .fetch_optional(conn)
            .await?;
    Ok(value
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default())
}

/// The tools setting. Needs `admin.ai.read`.
///
/// # Errors
/// `Forbidden`; database errors.
pub async fn settings(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<ToolSettings, AdminError> {
    access.require(AdminPermission::AiRead)?;
    read_settings(conn).await
}

fn check_settings(input: &ToolSettings) -> Result<ToolSettings, AdminError> {
    let mut domains: Vec<String> = input
        .allowed_domains
        .iter()
        .map(|d| d.trim().trim_end_matches('.').to_ascii_lowercase())
        .filter(|d| !d.is_empty())
        .collect();
    if domains.len() > 200
        || domains
            .iter()
            .any(|d| !valid_domain(d) || !d.contains('.') && d != "localhost")
    {
        return Err(invalid("allowed_domains"));
    }
    domains.sort();
    domains.dedup();
    if !(1..=20).contains(&input.max_calls_per_answer) {
        return Err(invalid("max_calls_per_answer"));
    }
    if !(1..=60).contains(&input.timeout_seconds) {
        return Err(invalid("timeout_seconds"));
    }
    if !(1..=1024).contains(&input.max_response_kb) {
        return Err(invalid("max_response_kb"));
    }
    Ok(ToolSettings {
        allowed_domains: domains,
        ..input.clone()
    })
}

/// Changes the tools setting. Needs `admin.ai.manage`.
///
/// # Errors
/// `Forbidden`; `Validation`; database errors.
pub async fn update_settings(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    input: &ToolSettings,
    meta: &RequestMeta,
) -> Result<ToolSettings, AdminError> {
    access.require(AdminPermission::AiManage)?;
    let new = check_settings(input)?;
    let before = read_settings(tx).await?;
    sqlx::query(
        "INSERT INTO platform_settings (key, value, updated_at, updated_by)
         VALUES ($1, $2, now(), $3)
         ON CONFLICT (key) DO UPDATE
            SET value = EXCLUDED.value, updated_at = now(), updated_by = EXCLUDED.updated_by",
    )
    .bind(SETTING)
    .bind(json!(new))
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "settings.tools.updated",
        ("settings", SETTING),
        json!({ "from": before, "to": new }),
        meta,
    )
    .await?;
    Ok(new)
}

// ---------- for calls ----------

/// A tool ready to be offered to a model and called.
#[derive(Clone, Debug)]
pub struct RuntimeTool {
    pub id: Uuid,
    /// `http` or a Google kind.
    pub kind: String,
    pub name: Localized,
    pub description: String,
    pub def: ToolDef,
    /// In a goal's task, each call waits for a person's approval.
    pub requires_approval: bool,
}

/// Tools for one answer, with the limits for their calls.
#[derive(Clone, Debug)]
pub struct RuntimeTools {
    pub tools: Vec<RuntimeTool>,
    pub limits: CallLimits,
    pub max_calls: usize,
}

/// The enabled tools among `ids`, with their secrets opened. Tools whose
/// secret can't be opened are left out.
///
/// # Errors
/// Database errors.
pub async fn runtime(
    conn: &mut PgConnection,
    secrets: &SecretBox,
    policy: EndpointPolicy,
    ids: &[Uuid],
) -> Result<RuntimeTools, AdminError> {
    let limits = call_limits(conn, policy).await?;
    let max_calls = usize::try_from(read_settings(conn).await?.max_calls_per_answer).unwrap_or(5);
    type Row = (
        Uuid,
        String,
        String,
        sqlx::types::Json<Localized>,
        String,
        String,
        String,
        sqlx::types::Json<Vec<ParamSpec>>,
        Option<String>,
        Option<Vec<u8>>,
        bool,
        Option<String>,
        Option<serde_json::Value>,
    );
    let rows: Vec<Row> = if ids.is_empty() {
        Vec::new()
    } else {
        sqlx::query_as(
            "SELECT id, key, kind, name, description, method, url_template, parameters, secret_header,
                    secret_sealed, requires_approval, mcp_tool, input_schema
               FROM tools WHERE enabled AND id = ANY($1) ORDER BY sort_order, key",
        )
        .bind(ids)
        .fetch_all(&mut *conn)
        .await?
    };
    let tools = rows
        .into_iter()
        .filter_map(
            |(
                id,
                key,
                kind,
                name,
                description,
                method,
                url_template,
                params,
                header,
                sealed,
                requires_approval,
                mcp_tool,
                input_schema,
            )| {
                let secret = match (header, sealed) {
                    (Some(h), Some(s)) => {
                        let opened = secrets.open(&s, &secret_context(id)).ok()?;
                        Some((h, String::from_utf8(opened).ok()?))
                    }
                    _ => None,
                };
                Some(RuntimeTool {
                    id,
                    kind,
                    requires_approval,
                    name: name.0,
                    description,
                    def: ToolDef {
                        key,
                        method,
                        url_template,
                        params: params.0,
                        secret,
                        mcp: mcp_tool
                            .zip(input_schema)
                            .map(|(name, input_schema)| McpTool {
                                name,
                                description: String::new(),
                                input_schema,
                            }),
                    },
                })
            },
        )
        .collect();
    Ok(RuntimeTools {
        tools,
        limits,
        max_calls,
    })
}

/// The limits every tool call (and MCP request) is held to.
///
/// # Errors
/// Database errors.
pub async fn call_limits(
    conn: &mut PgConnection,
    policy: EndpointPolicy,
) -> Result<CallLimits, AdminError> {
    let settings = read_settings(conn).await?;
    Ok(CallLimits {
        allowed_domains: settings.allowed_domains,
        timeout: Duration::from_secs(u64::try_from(settings.timeout_seconds).unwrap_or(10)),
        max_response_bytes: usize::try_from(settings.max_response_kb).unwrap_or(64) * 1024,
        policy,
    })
}

// ---------- tools on MCP servers ----------

/// An MCP server to read tools from.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct McpServerInput {
    /// The server's address: `https://…`.
    pub url: String,
    /// A header to send its key in, such as `Authorization`; empty for none.
    #[serde(default)]
    pub secret_header: Option<String>,
    /// The key (for example `Bearer abc…`). Never shown again.
    #[serde(default)]
    pub secret_value: Option<String>,
}

/// A tool a server offers.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct McpFound {
    /// Its name on the server.
    pub name: String,
    pub description: String,
    /// The key it would get here (`<prefix>_<name>`).
    pub key: String,
    /// Already added from this server.
    pub added: bool,
}

/// Tools to add from a server.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct McpImport {
    #[serde(flatten)]
    pub server: McpServerInput,
    /// Starts each tool's key, e.g. `github`: lower case, digits and `_`.
    pub prefix: String,
    /// The tools' names on the server.
    pub tools: Vec<String>,
}

/// What adding tools did.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct McpImported {
    /// New tools (switched off until staff turn them on).
    pub added: Vec<Uuid>,
    /// Names skipped: already added, unknown to the server, or a key in use.
    pub skipped: Vec<String>,
}

fn mcp_url(url: &str, policy: EndpointPolicy) -> Result<String, AdminError> {
    let url = url.trim();
    let parsed = url::Url::parse(url).map_err(|_| invalid("url"))?;
    let local = policy == EndpointPolicy::AllowLocalForTests
        && parsed.scheme() == "http"
        && parsed.host_str() == Some("127.0.0.1");
    if url.len() > 2000
        || !(parsed.scheme() == "https" || local)
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.fragment().is_some()
    {
        return Err(invalid("url"));
    }
    Ok(url.to_owned())
}

fn mcp_secret(input: &McpServerInput) -> Result<Option<(String, String)>, AdminError> {
    let header = check_header(input.secret_header.as_deref())?;
    let value = input
        .secret_value
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());
    match (header, value) {
        (None, None) => Ok(None),
        (Some(h), Some(v)) if v.len() <= 4096 && !v.chars().any(char::is_control) => {
            Ok(Some((h, v.to_owned())))
        }
        _ => Err(invalid("secret_value")),
    }
}

/// The key a server's tool gets here.
#[must_use]
pub fn mcp_key(prefix: &str, name: &str) -> String {
    let clean = |s: &str| {
        let mut out = String::new();
        for c in s.chars() {
            let c = c.to_ascii_lowercase();
            if c.is_ascii_lowercase() || c.is_ascii_digit() {
                out.push(c);
            } else if !out.ends_with('_') {
                out.push('_');
            }
        }
        out.trim_matches('_').to_owned()
    };
    let key = format!("{}_{}", clean(prefix), clean(name));
    key.chars()
        .take(48)
        .collect::<String>()
        .trim_end_matches('_')
        .to_owned()
}

/// Reads the tools an MCP server offers. Needs `admin.ai.manage`.
///
/// # Errors
/// `Forbidden`; `Validation` on `url` (also with the server's failure as
/// the code: `domain_not_allowed`, `unreachable`, `credentials_rejected`,
/// …), `secret_header`, `secret_value`; database errors.
pub async fn mcp_discover(
    conn: &mut PgConnection,
    access: &PlatformAccess,
    policy: EndpointPolicy,
    input: &McpServerInput,
    prefix: &str,
) -> Result<Vec<(McpTool, McpFound)>, AdminError> {
    access.require(AdminPermission::AiManage)?;
    let url = mcp_url(&input.url, policy)?;
    let secret = mcp_secret(input)?;
    let limits = call_limits(conn, policy).await?;
    let tools = ai::mcp::list_tools(&url, secret.as_ref(), &limits)
        .await
        .map_err(|(code, _)| AdminError::Validation { field: "url", code })?;
    let added: Vec<String> =
        sqlx::query_scalar("SELECT mcp_tool FROM tools WHERE kind = 'mcp' AND url_template = $1")
            .bind(&url)
            .fetch_all(&mut *conn)
            .await?;
    let prefix = if prefix.trim().is_empty() {
        "mcp"
    } else {
        prefix
    };
    Ok(tools
        .into_iter()
        .map(|t| {
            let found = McpFound {
                key: mcp_key(prefix, &t.name),
                added: added.contains(&t.name),
                name: t.name.clone(),
                description: t.description.clone(),
            };
            (t, found)
        })
        .collect())
}

/// Adds the chosen tools of a server (read with [`mcp_discover`]), switched
/// off. Each keeps its own sealed copy of the key. Needs `admin.ai.manage`.
///
/// # Errors
/// `Forbidden`; `Validation` (`prefix`, `tools`, `secret_value`); database
/// errors.
pub async fn mcp_import(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    secrets: &SecretBox,
    policy: EndpointPolicy,
    input: &McpImport,
    found: &[(McpTool, McpFound)],
    meta: &RequestMeta,
) -> Result<McpImported, AdminError> {
    access.require(AdminPermission::AiManage)?;
    let prefix = input.prefix.trim();
    if check_key(prefix).is_err() || prefix.len() > 20 {
        return Err(invalid("prefix"));
    }
    if input.tools.is_empty() || input.tools.len() > ai::mcp::MAX_TOOLS {
        return Err(invalid("tools"));
    }
    let url = mcp_url(&input.server.url, policy)?;
    let secret = mcp_secret(&input.server)?;
    let mut out = McpImported {
        added: Vec::new(),
        skipped: Vec::new(),
    };
    for name in &input.tools {
        let Some((tool, f)) = found.iter().find(|(t, f)| &t.name == name && !f.added) else {
            out.skipped.push(name.clone());
            continue;
        };
        let key = mcp_key(prefix, &tool.name);
        if check_key(&key).is_err() {
            out.skipped.push(name.clone());
            continue;
        }
        let id = Uuid::now_v7();
        let (header, sealed) = match &secret {
            Some((h, v)) => (
                Some(h.clone()),
                Some(
                    secrets
                        .seal(v.as_bytes(), &secret_context(id))
                        .map_err(|_| invalid("secret_value"))?,
                ),
            ),
            None => (None, None),
        };
        let description = if tool.description.is_empty() {
            format!("The {} tool of an MCP server.", tool.name)
        } else {
            tool.description.clone()
        };
        let inserted = sqlx::query(
            "INSERT INTO tools (id, key, kind, name, summary, description, method, url_template,
                                parameters, secret_header, secret_sealed, enabled, updated_by,
                                requires_approval, mcp_tool, input_schema)
             VALUES ($1, $2, 'mcp', $3, '{}', $4, 'POST', $5, '[]', $6, $7, false, $8, false, $9, $10)
             ON CONFLICT (key) DO NOTHING",
        )
        .bind(id)
        .bind(&key)
        .bind(json!({ "en": tool.name.chars().take(80).collect::<String>() }))
        .bind(&description)
        .bind(&url)
        .bind(&header)
        .bind(sealed)
        .bind(access.user_id)
        .bind(&tool.name)
        .bind(&tool.input_schema)
        .execute(&mut **tx)
        .await?
        .rows_affected();
        if inserted == 0 {
            out.skipped.push(f.name.clone());
            continue;
        }
        out.added.push(id);
    }
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "tool.mcp_imported",
        ("tool", &url),
        json!({ "url": url, "prefix": prefix, "added": out.added.len(),
                "skipped": out.skipped, "secret": secret.is_some() }),
        meta,
    )
    .await?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_headers_and_settings_are_checked() {
        assert!(check_key("weather_now").is_ok());
        assert!(check_key("Weather").is_err());
        assert!(check_key("1x").is_err());
        assert_eq!(
            check_header(Some(" X-Api-Key ")).ok(),
            Some(Some("X-Api-Key".to_owned()))
        );
        assert_eq!(check_header(Some("")).ok(), Some(None));
        assert_eq!(mcp_key("github", "createIssue"), "github_createissue");
        assert_eq!(
            mcp_key("Git Hub", "search-repos.v2"),
            "git_hub_search_repos_v2"
        );
        assert!(mcp_key("x", &"a".repeat(80)).len() <= 48);
        assert!(check_header(Some("Host")).is_err());
        assert!(check_header(Some("X Key")).is_err());
        let ok = check_settings(&ToolSettings {
            allowed_domains: vec![" API.Example.com ".into(), "api.example.com".into()],
            ..ToolSettings::default()
        });
        assert_eq!(
            ok.ok().map(|s| s.allowed_domains),
            Some(vec!["api.example.com".to_owned()])
        );
        assert!(
            check_settings(&ToolSettings {
                allowed_domains: vec!["https://x.com".into()],
                ..ToolSettings::default()
            })
            .is_err()
        );
        assert!(
            check_settings(&ToolSettings {
                max_calls_per_answer: 0,
                ..ToolSettings::default()
            })
            .is_err()
        );
    }
}
