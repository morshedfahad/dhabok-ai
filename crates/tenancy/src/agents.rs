//! Agents (roadmap step 4, part B): set up per workspace, versioned.
//!
//! An agent has a name and description, and a versioned setup: its
//! instructions and model. Saving a different setup adds a version;
//! restoring an old version adds a new one with the old setup, so history is
//! never rewritten. Everything here needs the organization's `agents`
//! module, `agent.read` in the workspace to look and `agent.manage` to
//! change. Changes are audited.

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Postgres, Row as _, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::access::{Access, Permission};
use crate::audit::{self, Event};
use crate::context::{self, RequestMeta};
use crate::error::TenancyError;
use crate::modules::{Localized, keys, require_module};
use crate::tenants::{require_member, validate_name};

const DESCRIPTION_MAX: usize = 500;
const INSTRUCTIONS_MAX: usize = 20_000;

/// A model members can choose for an agent.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ModelChoice {
    pub id: Uuid,
    pub name: String,
    pub is_default: bool,
}

/// A starting point published by the platform.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct TemplateChoice {
    pub id: Uuid,
    #[schema(value_type = Object)]
    pub name: Localized,
    #[schema(value_type = Object)]
    pub description: Localized,
    pub instructions: String,
    /// `None`: the default model.
    pub model_id: Option<Uuid>,
}

/// What the agent forms offer.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct AgentOptions {
    /// Switched-on models, default first.
    pub models: Vec<ModelChoice>,
    pub templates: Vec<TemplateChoice>,
    /// The organization has the knowledge module, so agents may use it.
    pub knowledge: bool,
    /// Switched-on tools agents may use (empty without the tools module).
    pub tools: Vec<ToolChoice>,
    /// Active capabilities agents may offer: the platform's and the
    /// organization's own.
    pub capabilities: Vec<CapabilityChoice>,
}

/// A capability an agent may offer.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct CapabilityChoice {
    pub key: String,
    #[schema(value_type = Object)]
    pub name: Localized,
    #[schema(value_type = Object)]
    pub description: Localized,
    /// Every use waits for a person's approval.
    pub requires_approval: bool,
}

/// Who the agent is, used when work is matched to agents and in its
/// instructions: free text, never a fixed list.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Profile {
    /// e.g. "Marketing Manager".
    #[serde(default)]
    pub role: String,
    /// What it works towards.
    #[serde(default)]
    pub goal: String,
    /// Experience and style.
    #[serde(default)]
    pub background: String,
    /// Capability keys it offers (see `agent-options`).
    #[serde(default)]
    pub capability_keys: Vec<String>,
}

/// Work to match agents to.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct MatchInput {
    /// Capability keys the work needs.
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// A role like the one wanted, e.g. "marketing manager".
    #[serde(default)]
    pub role: Option<String>,
    /// Most results, 1–20 (default 5).
    #[serde(default)]
    pub limit: Option<usize>,
}

/// A tool an agent may use.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ToolChoice {
    pub id: Uuid,
    #[schema(value_type = Object)]
    pub name: Localized,
    #[schema(value_type = Object)]
    pub summary: Localized,
}

/// Most tools on one agent.
pub const MAX_TOOLS: usize = 10;

/// An agent with its current setup.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct AgentView {
    pub id: Uuid,
    pub workspace_id: Uuid,
    pub name: String,
    pub description: String,
    /// The current version's number.
    pub version: i32,
    pub instructions: String,
    /// `None`: the platform's default model.
    pub model_id: Option<Uuid>,
    /// The chosen model's name, or the default model's when none is chosen.
    /// `None` when there is no such model.
    pub model_name: Option<String>,
    /// The chosen model is switched off (or its provider is); pick another.
    pub model_unavailable: bool,
    /// Answers from the workspace's documents.
    pub use_knowledge: bool,
    /// Tools it may call.
    pub tool_ids: Vec<Uuid>,
    #[serde(flatten)]
    pub profile: Profile,
    /// `permanent` (a reusable identity) or `temporary` (set up for one
    /// objective, kept for history).
    pub kind: String,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
    /// The caller may change it.
    pub can_manage: bool,
    /// The caller may chat with it.
    pub can_chat: bool,
    /// `active`, `paused` (its steps wait) or `stopped` (no new work).
    pub run_state: String,
    /// Credits it may use per calendar month (UTC); `None`: no limit.
    pub monthly_limit: Option<f64>,
    /// Credits it has used this month.
    pub month_spent: f64,
}

/// A workspace's agents, and whether the caller may add or change them.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct AgentList {
    pub can_manage: bool,
    pub agents: Vec<AgentView>,
}

/// One saved setup.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct AgentVersionView {
    pub version: i32,
    pub instructions: String,
    pub model_id: Option<Uuid>,
    pub model_name: Option<String>,
    pub use_knowledge: bool,
    pub tool_ids: Vec<Uuid>,
    #[serde(flatten)]
    pub profile: Profile,
    /// Set when this version restored an older one.
    pub restored_from: Option<i32>,
    pub created_by_name: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

/// A new agent.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct AgentInput {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub instructions: String,
    /// Omit for the default model.
    #[serde(default)]
    pub model_id: Option<Uuid>,
    /// Answer from the workspace's documents.
    #[serde(default)]
    pub use_knowledge: bool,
    /// Tools it may call.
    #[serde(default)]
    pub tool_ids: Vec<Uuid>,
    /// The template it started from, if any.
    #[serde(default)]
    pub template_id: Option<Uuid>,
    #[serde(flatten)]
    pub profile: Profile,
}

/// Changes to an agent. A different setup (instructions, model, knowledge)
/// adds a version.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct AgentUpdate {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub instructions: String,
    #[serde(default)]
    pub model_id: Option<Uuid>,
    #[serde(default)]
    pub use_knowledge: bool,
    #[serde(default)]
    pub tool_ids: Vec<Uuid>,
    #[serde(flatten)]
    pub profile: Profile,
    /// The version the form was loaded from. When given and the agent has
    /// moved on, the save is refused (`version_changed`) so nobody's work is
    /// overwritten unseen.
    #[serde(default)]
    pub base_version: Option<i32>,
}

struct Checked {
    name: String,
    description: String,
    instructions: String,
}

fn check(name: &str, description: &str, instructions: &str) -> Result<Checked, TenancyError> {
    let name = validate_name(name)?;
    let description = description.trim();
    if description.chars().count() > DESCRIPTION_MAX
        || description
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\r')
    {
        return Err(TenancyError::field("description", "invalid"));
    }
    let instructions = instructions.trim();
    if instructions.is_empty() {
        return Err(TenancyError::field("instructions", "required"));
    }
    if instructions.chars().count() > INSTRUCTIONS_MAX {
        return Err(TenancyError::field("instructions", "too_long"));
    }
    if instructions
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err(TenancyError::field("instructions", "invalid"));
    }
    Ok(Checked {
        name,
        description: description.to_owned(),
        instructions: instructions.to_owned(),
    })
}

const ROLE_MAX: usize = 100;
const GOAL_MAX: usize = 1000;
const BACKGROUND_MAX: usize = 2000;

fn check_text(
    field: &'static str,
    text: &str,
    max: usize,
    multiline: bool,
) -> Result<String, TenancyError> {
    let text = text.trim();
    if text.chars().count() > max
        || text
            .chars()
            .any(|c| c.is_control() && !(multiline && matches!(c, '\n' | '\r' | '\t')))
    {
        return Err(TenancyError::field(field, "invalid_text"));
    }
    Ok(text.to_owned())
}

/// Checks the profile's text and the form of its capability keys (not
/// whether they exist: see [`check_capabilities`]).
fn check_profile(p: &Profile) -> Result<Profile, TenancyError> {
    Ok(Profile {
        role: check_text("role", &p.role, ROLE_MAX, false)?,
        goal: check_text("goal", &p.goal, GOAL_MAX, true)?,
        background: check_text("background", &p.background, BACKGROUND_MAX, true)?,
        capability_keys: workforce::normalize_keys(
            &p.capability_keys,
            workforce::MAX_AGENT_CAPABILITIES,
        )
        .ok_or_else(|| TenancyError::field("capability_keys", "invalid"))?,
    })
}

/// Refuses capability keys that aren't active for the organization (the
/// platform's or its own); keys in `keep` may stay while archived.
async fn check_capabilities(
    conn: &mut PgConnection,
    keys: &[String],
    keep: &[String],
) -> Result<(), TenancyError> {
    let new: Vec<&String> = keys.iter().filter(|k| !keep.contains(k)).collect();
    if new.is_empty() {
        return Ok(());
    }
    let found: i64 = sqlx::query_scalar(
        "SELECT count(DISTINCT key) FROM capabilities WHERE status = 'active' AND key = ANY($1)",
    )
    .bind(&new)
    .fetch_one(conn)
    .await?;
    if found == i64::try_from(new.len()).unwrap_or(0) {
        Ok(())
    } else {
        Err(TenancyError::field("capability_keys", "invalid"))
    }
}

/// Refuses a model that isn't switched on (with its provider).
async fn check_model(conn: &mut PgConnection, model_id: Option<Uuid>) -> Result<(), TenancyError> {
    let Some(id) = model_id else { return Ok(()) };
    let ok: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM ai_models m JOIN ai_providers p ON p.id = m.provider_id
                         WHERE m.id = $1 AND m.enabled AND p.enabled AND m.kind = 'chat')",
    )
    .bind(id)
    .fetch_one(conn)
    .await?;
    if ok {
        Ok(())
    } else {
        Err(TenancyError::field("model_id", "invalid"))
    }
}

/// Opens a transaction for one workspace's agents and checks the module and
/// `agent.read` there. Unknown or unreadable workspaces are `NotFound`.
pub(crate) async fn open(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
) -> Result<(Transaction<'static, Postgres>, Access), TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    if !access.can_in(Permission::AgentRead, workspace_id)
        || !crate::workspaces::exists(&mut tx, tenant_id, workspace_id).await?
    {
        return Err(TenancyError::NotFound);
    }
    require_module(&mut tx, tenant_id, keys::AGENTS).await?;
    Ok((tx, access))
}

/// Model columns: the chosen model's name, or the current default's.
macro_rules! model_columns {
    () => {
        "coalesce(m.name, d.name) AS model_name,
         (v.model_id IS NOT NULL AND NOT coalesce(m.enabled AND mp.enabled, false)) AS model_unavailable"
    };
}

macro_rules! model_joins {
    () => {
        " LEFT JOIN ai_models m ON m.id = v.model_id
          LEFT JOIN ai_providers mp ON mp.id = m.provider_id
          LEFT JOIN LATERAL (SELECT dm.name FROM ai_models dm JOIN ai_providers dp ON dp.id = dm.provider_id
                              WHERE v.model_id IS NULL AND dm.kind = 'chat' AND dm.is_default AND dm.enabled AND dp.enabled) d ON true "
    };
}

/// Agents of one workspace with their current version; `$tail` filters and sorts.
macro_rules! agent_select {
    ($tail:literal) => {
        concat!(
            "SELECT a.id, a.workspace_id, a.name, a.description, a.current_version, a.updated_at,
                    v.instructions, v.model_id, v.use_knowledge, v.tool_ids,
                    v.role, v.goal, v.background, v.capability_keys, v.kind,
                    a.run_state, a.monthly_limit::float8 AS monthly_limit,
                    (SELECT coalesce(-sum(c.amount), 0)::float8
                       FROM credit_entries c JOIN ai_usage u ON u.id = c.usage_id
                      WHERE c.tenant_id = a.tenant_id AND u.agent_id = a.id
                        AND c.created_at >= date_trunc('month', now(), 'UTC')) AS month_spent, ",
            model_columns!(),
            " FROM agents a
              JOIN agent_versions v ON v.agent_id = a.id AND v.version = a.current_version ",
            model_joins!(),
            " WHERE a.tenant_id = $1 AND a.workspace_id = $2 ",
            $tail
        )
    };
}

fn profile(r: &PgRow) -> Result<Profile, sqlx::Error> {
    Ok(Profile {
        role: r.try_get("role")?,
        goal: r.try_get("goal")?,
        background: r.try_get("background")?,
        capability_keys: r.try_get("capability_keys")?,
    })
}

fn agent_view(r: &PgRow, can_manage: bool) -> Result<AgentView, sqlx::Error> {
    Ok(AgentView {
        id: r.try_get("id")?,
        workspace_id: r.try_get("workspace_id")?,
        name: r.try_get("name")?,
        description: r.try_get("description")?,
        version: r.try_get("current_version")?,
        instructions: r.try_get("instructions")?,
        model_id: r.try_get("model_id")?,
        model_name: r.try_get("model_name")?,
        model_unavailable: r.try_get("model_unavailable")?,
        use_knowledge: r.try_get("use_knowledge")?,
        tool_ids: r.try_get("tool_ids")?,
        profile: profile(r)?,
        kind: r.try_get("kind")?,
        updated_at: r.try_get("updated_at")?,
        // Every role that manages agents also chats with them.
        can_chat: can_manage,
        can_manage,
        run_state: r.try_get("run_state")?,
        monthly_limit: r.try_get("monthly_limit")?,
        month_spent: r.try_get("month_spent")?,
    })
}

pub(crate) async fn load(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    workspace_id: Uuid,
    agent_id: Uuid,
    can_manage: bool,
) -> Result<AgentView, TenancyError> {
    let row = sqlx::query(agent_select!("AND a.id = $3"))
        .bind(tenant_id)
        .bind(workspace_id)
        .bind(agent_id)
        .fetch_optional(conn)
        .await?
        .ok_or(TenancyError::NotFound)?;
    Ok(agent_view(&row, can_manage)?)
}

/// Models and templates for the agent forms (any member, with the module).
///
/// # Errors
/// `NotFound` for non-members; `ModuleNotEnabled`; database errors.
pub async fn options(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<AgentOptions, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    require_member(&mut tx, tenant_id, actor).await?;
    require_module(&mut tx, tenant_id, keys::AGENTS).await?;
    let models = sqlx::query(
        "SELECT m.id, m.name, m.is_default FROM ai_models m JOIN ai_providers p ON p.id = m.provider_id
          WHERE m.enabled AND p.enabled AND m.kind = 'chat'
          ORDER BY m.is_default DESC, m.sort_order, m.name",
    )
    .fetch_all(&mut *tx)
    .await?
    .iter()
    .map(|r| {
        Ok(ModelChoice {
            id: r.try_get("id")?,
            name: r.try_get("name")?,
            is_default: r.try_get("is_default")?,
        })
    })
    .collect::<Result<Vec<_>, sqlx::Error>>()?;
    let templates = sqlx::query(
        "SELECT id, name, description, instructions, model_id FROM agent_templates
          WHERE published ORDER BY sort_order, created_at",
    )
    .fetch_all(&mut *tx)
    .await?
    .iter()
    .map(|r| {
        Ok(TemplateChoice {
            id: r.try_get("id")?,
            name: serde_json::from_value(r.try_get("name")?).unwrap_or_default(),
            description: serde_json::from_value(r.try_get("description")?).unwrap_or_default(),
            instructions: r.try_get("instructions")?,
            model_id: r.try_get("model_id")?,
        })
    })
    .collect::<Result<Vec<_>, sqlx::Error>>()?;
    let enabled = crate::modules::enabled(&mut tx, tenant_id).await?;
    let knowledge = enabled.iter().any(|k| k == keys::KNOWLEDGE);
    let tools = if enabled.iter().any(|k| k == keys::TOOLS) {
        sqlx::query("SELECT id, name, summary FROM tools WHERE enabled ORDER BY sort_order, key")
            .fetch_all(&mut *tx)
            .await?
            .iter()
            .map(|r| {
                Ok(ToolChoice {
                    id: r.try_get("id")?,
                    name: serde_json::from_value(r.try_get("name")?).unwrap_or_default(),
                    summary: serde_json::from_value(r.try_get("summary")?).unwrap_or_default(),
                })
            })
            .collect::<Result<Vec<_>, sqlx::Error>>()?
    } else {
        Vec::new()
    };
    let capabilities = sqlx::query(
        "SELECT DISTINCT ON (key) key, name, description, requires_approval FROM capabilities
          WHERE status = 'active'
          ORDER BY key, tenant_id NULLS LAST",
    )
    .fetch_all(&mut *tx)
    .await?
    .iter()
    .map(|r| {
        Ok(CapabilityChoice {
            key: r.try_get("key")?,
            name: serde_json::from_value(r.try_get("name")?).unwrap_or_default(),
            description: serde_json::from_value(r.try_get("description")?).unwrap_or_default(),
            requires_approval: r.try_get("requires_approval")?,
        })
    })
    .collect::<Result<Vec<_>, sqlx::Error>>()?;
    tx.commit().await?;
    Ok(AgentOptions {
        models,
        templates,
        knowledge,
        tools,
        capabilities,
    })
}

/// A workspace's agents, by name.
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn list(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
) -> Result<AgentList, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let manage = access.can_in(Permission::AgentManage, workspace_id);
    let chat = access.can_in(Permission::AgentChat, workspace_id);
    let rows = sqlx::query(agent_select!("ORDER BY a.name"))
        .bind(tenant_id)
        .bind(workspace_id)
        .fetch_all(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(AgentList {
        can_manage: manage,
        agents: rows
            .iter()
            .map(|r| {
                agent_view(r, manage).map(|mut a| {
                    a.can_chat = chat;
                    a
                })
            })
            .collect::<Result<_, _>>()?,
    })
}

/// One agent.
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn get(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    agent_id: Uuid,
) -> Result<AgentView, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let manage = access.can_in(Permission::AgentManage, workspace_id);
    let mut view = load(&mut tx, tenant_id, workspace_id, agent_id, manage).await?;
    view.can_chat = access.can_in(Permission::AgentChat, workspace_id);
    tx.commit().await?;
    Ok(view)
}

#[allow(clippy::too_many_arguments)]
async fn insert_version(
    tx: &mut Transaction<'static, Postgres>,
    tenant_id: Uuid,
    agent_id: Uuid,
    version: i32,
    instructions: &str,
    model_id: Option<Uuid>,
    use_knowledge: bool,
    tool_ids: &[Uuid],
    profile: &Profile,
    template_id: Option<Uuid>,
    restored_from: Option<i32>,
    actor: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO agent_versions
             (id, tenant_id, agent_id, version, instructions, model_id, use_knowledge, template_id,
              restored_from, created_by, tool_ids, role, goal, background, capability_keys)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
    )
    .bind(Uuid::now_v7())
    .bind(tenant_id)
    .bind(agent_id)
    .bind(version)
    .bind(instructions)
    .bind(model_id)
    .bind(use_knowledge)
    .bind(template_id)
    .bind(restored_from)
    .bind(actor)
    .bind(tool_ids)
    .bind(&profile.role)
    .bind(&profile.goal)
    .bind(&profile.background)
    .bind(&profile.capability_keys)
    .execute(&mut **tx)
    .await
    .map(|_| ())
}

/// Checks an agent's tools: at most [`MAX_TOOLS`], each switched on (tools
/// in `keep` may stay while switched off). Returns them sorted, once each.
async fn check_tools(
    conn: &mut PgConnection,
    ids: &[Uuid],
    keep: &[Uuid],
) -> Result<Vec<Uuid>, TenancyError> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    if ids.len() > MAX_TOOLS {
        return Err(TenancyError::field("tool_ids", "too_many"));
    }
    let new: Vec<Uuid> = ids.iter().filter(|i| !keep.contains(i)).copied().collect();
    if !new.is_empty() {
        let found: i64 =
            sqlx::query_scalar("SELECT count(*) FROM tools WHERE enabled AND id = ANY($1)")
                .bind(&new)
                .fetch_one(conn)
                .await?;
        if found != i64::try_from(new.len()).unwrap_or(0) {
            return Err(TenancyError::field("tool_ids", "invalid"));
        }
    }
    Ok(ids)
}

pub(crate) fn forbid_unless(access: &Access, workspace_id: Uuid) -> Result<(), TenancyError> {
    if access.can_in(Permission::AgentManage, workspace_id) {
        Ok(())
    } else {
        Err(TenancyError::Forbidden)
    }
}

/// Creates an agent with its first version (needs `agent.manage`).
///
/// # Errors
/// `NotFound`, `Forbidden`, `ModuleNotEnabled`, validation errors,
/// `Conflict("agent_exists")` for a name already used in the workspace.
pub async fn create(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    input: &AgentInput,
    meta: &RequestMeta,
) -> Result<AgentView, TenancyError> {
    let checked = check(&input.name, &input.description, &input.instructions)?;
    let prof = check_profile(&input.profile)?;
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    forbid_unless(&access, workspace_id)?;
    check_model(&mut tx, input.model_id).await?;
    let tool_ids = check_tools(&mut tx, &input.tool_ids, &[]).await?;
    check_capabilities(&mut tx, &prof.capability_keys, &[]).await?;
    if let Some(template) = input.template_id {
        let published: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM agent_templates WHERE id = $1 AND published)",
        )
        .bind(template)
        .fetch_one(&mut *tx)
        .await?;
        if !published {
            return Err(TenancyError::field("template_id", "invalid"));
        }
    }
    let id = Uuid::now_v7();
    let inserted = sqlx::query(
        "INSERT INTO agents (id, tenant_id, workspace_id, name, description, created_by)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (tenant_id, workspace_id, name) DO NOTHING",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(&checked.name)
    .bind(&checked.description)
    .bind(actor)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if inserted == 0 {
        return Err(TenancyError::Conflict("agent_exists"));
    }
    insert_version(
        &mut tx,
        tenant_id,
        id,
        1,
        &checked.instructions,
        input.model_id,
        input.use_knowledge,
        &tool_ids,
        &prof,
        input.template_id,
        None,
        actor,
    )
    .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "agent.created",
            target_type: "agent",
            target_id: Some(id.to_string()),
            metadata: json!({
                "name": checked.name, "model_id": input.model_id, "template_id": input.template_id,
                "use_knowledge": input.use_knowledge, "tool_ids": tool_ids,
                "role": prof.role, "capability_keys": prof.capability_keys,
            }),
        },
        meta,
    )
    .await?;
    let view = load(&mut tx, tenant_id, workspace_id, id, true).await?;
    tx.commit().await?;
    Ok(view)
}

/// An agent's current version and setup.
struct Setup {
    version: i32,
    instructions: String,
    model_id: Option<Uuid>,
    use_knowledge: bool,
    tool_ids: Vec<Uuid>,
    profile: Profile,
}

/// Locks the agent and returns its current version and setup.
async fn lock_current(
    tx: &mut Transaction<'static, Postgres>,
    tenant_id: Uuid,
    workspace_id: Uuid,
    agent_id: Uuid,
) -> Result<Setup, TenancyError> {
    let r = sqlx::query(
        "SELECT a.current_version, v.instructions, v.model_id, v.use_knowledge, v.tool_ids,
                v.role, v.goal, v.background, v.capability_keys
           FROM agents a JOIN agent_versions v ON v.agent_id = a.id AND v.version = a.current_version
          WHERE a.tenant_id = $1 AND a.workspace_id = $2 AND a.id = $3
          FOR UPDATE OF a",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(agent_id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(TenancyError::NotFound)?;
    Ok(Setup {
        version: r.try_get("current_version")?,
        instructions: r.try_get("instructions")?,
        model_id: r.try_get("model_id")?,
        use_knowledge: r.try_get("use_knowledge")?,
        tool_ids: r.try_get("tool_ids")?,
        profile: profile(&r)?,
    })
}

/// Saves changes (needs `agent.manage`). A different setup adds a version.
///
/// # Errors
/// As [`create`], plus `Conflict("version_changed")` when `base_version` is
/// stale.
pub async fn update(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    agent_id: Uuid,
    input: &AgentUpdate,
    meta: &RequestMeta,
) -> Result<AgentView, TenancyError> {
    let checked = check(&input.name, &input.description, &input.instructions)?;
    let prof = check_profile(&input.profile)?;
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let Setup {
        version: current,
        instructions,
        model_id,
        use_knowledge,
        tool_ids: old_tools,
        profile: old_profile,
    } = lock_current(&mut tx, tenant_id, workspace_id, agent_id).await?;
    forbid_unless(&access, workspace_id)?;
    let tool_ids = check_tools(&mut tx, &input.tool_ids, &old_tools).await?;
    check_capabilities(&mut tx, &prof.capability_keys, &old_profile.capability_keys).await?;
    if input.base_version.is_some_and(|b| b != current) {
        return Err(TenancyError::Conflict("version_changed"));
    }
    let setup_changed = instructions != checked.instructions
        || model_id != input.model_id
        || use_knowledge != input.use_knowledge
        || old_profile != prof
        || {
            let mut old = old_tools.clone();
            old.sort_unstable();
            old != tool_ids
        };
    // A model that was switched off may stay while it's unchanged.
    if model_id != input.model_id {
        check_model(&mut tx, input.model_id).await?;
    }
    let taken: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM agents
                         WHERE tenant_id = $1 AND workspace_id = $2 AND name = $3 AND id <> $4)",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(&checked.name)
    .bind(agent_id)
    .fetch_one(&mut *tx)
    .await?;
    if taken {
        return Err(TenancyError::Conflict("agent_exists"));
    }
    let version = if setup_changed { current + 1 } else { current };
    if setup_changed {
        insert_version(
            &mut tx,
            tenant_id,
            agent_id,
            version,
            &checked.instructions,
            input.model_id,
            input.use_knowledge,
            &tool_ids,
            &prof,
            None,
            None,
            actor,
        )
        .await?;
    }
    sqlx::query(
        "UPDATE agents SET name = $4, description = $5, current_version = $6, updated_at = now()
          WHERE tenant_id = $1 AND workspace_id = $2 AND id = $3",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(agent_id)
    .bind(&checked.name)
    .bind(&checked.description)
    .bind(version)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "agent.updated",
            target_type: "agent",
            target_id: Some(agent_id.to_string()),
            metadata: json!({
                "name": checked.name,
                "version": { "from": current, "to": version },
                "model_id": { "from": model_id, "to": input.model_id },
                "use_knowledge": { "from": use_knowledge, "to": input.use_knowledge },
                "tool_ids": { "from": old_tools, "to": tool_ids },
                "role": { "from": old_profile.role, "to": prof.role },
                "capability_keys": { "from": old_profile.capability_keys, "to": prof.capability_keys },
            }),
        },
        meta,
    )
    .await?;
    let view = load(&mut tx, tenant_id, workspace_id, agent_id, true).await?;
    tx.commit().await?;
    Ok(view)
}

/// Every version of an agent, newest first.
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; database errors.
pub async fn versions(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    agent_id: Uuid,
) -> Result<Vec<AgentVersionView>, TenancyError> {
    let (mut tx, _) = open(pool, actor, tenant_id, workspace_id).await?;
    let here: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM agents WHERE tenant_id = $1 AND workspace_id = $2 AND id = $3)",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(agent_id)
    .fetch_one(&mut *tx)
    .await?;
    if !here {
        return Err(TenancyError::NotFound);
    }
    let rows = sqlx::query(concat!(
        "SELECT v.version, v.instructions, v.model_id, v.use_knowledge, v.tool_ids, v.restored_from, v.created_at,
                v.role, v.goal, v.background, v.capability_keys,
                u.display_name AS created_by_name, ",
        model_columns!(),
        " FROM agent_versions v LEFT JOIN users u ON u.id = v.created_by ",
        model_joins!(),
        " WHERE v.tenant_id = $1 AND v.agent_id = $2 ORDER BY v.version DESC"
    ))
    .bind(tenant_id)
    .bind(agent_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    rows.iter()
        .map(|r| {
            Ok(AgentVersionView {
                version: r.try_get("version")?,
                instructions: r.try_get("instructions")?,
                model_id: r.try_get("model_id")?,
                model_name: r.try_get("model_name")?,
                use_knowledge: r.try_get("use_knowledge")?,
                tool_ids: r.try_get("tool_ids")?,
                profile: profile(r)?,
                restored_from: r.try_get("restored_from")?,
                created_by_name: r.try_get("created_by_name")?,
                created_at: r.try_get("created_at")?,
            })
        })
        .collect::<Result<_, sqlx::Error>>()
        .map_err(TenancyError::from)
}

/// Makes an old version current again by adding it as a new version (needs
/// `agent.manage`). Its model must still be switched on.
///
/// # Errors
/// `NotFound` (agent or version); `Forbidden`; `ModuleNotEnabled`;
/// `Conflict("model_unavailable")`; `Conflict("already_current")`.
pub async fn restore(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    agent_id: Uuid,
    version: i32,
    meta: &RequestMeta,
) -> Result<AgentView, TenancyError> {
    let (mut tx, access) = open(pool, actor, tenant_id, workspace_id).await?;
    let current = lock_current(&mut tx, tenant_id, workspace_id, agent_id)
        .await?
        .version;
    let row = sqlx::query(
        "SELECT instructions, model_id, use_knowledge, tool_ids, role, goal, background,
                capability_keys FROM agent_versions
          WHERE tenant_id = $1 AND agent_id = $2 AND version = $3",
    )
    .bind(tenant_id)
    .bind(agent_id)
    .bind(version)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(TenancyError::NotFound)?;
    let old: (String, Option<Uuid>, bool, Vec<Uuid>) = (
        row.try_get("instructions")?,
        row.try_get("model_id")?,
        row.try_get("use_knowledge")?,
        row.try_get("tool_ids")?,
    );
    let old_profile = profile(&row)?;
    forbid_unless(&access, workspace_id)?;
    if version == current {
        return Err(TenancyError::Conflict("already_current"));
    }
    if check_model(&mut tx, old.1).await.is_err() {
        return Err(TenancyError::Conflict("model_unavailable"));
    }
    let next = current + 1;
    insert_version(
        &mut tx,
        tenant_id,
        agent_id,
        next,
        &old.0,
        old.1,
        old.2,
        &old.3,
        &old_profile,
        None,
        Some(version),
        actor,
    )
    .await?;
    sqlx::query(
        "UPDATE agents SET current_version = $3, updated_at = now() WHERE tenant_id = $1 AND id = $2",
    )
    .bind(tenant_id)
    .bind(agent_id)
    .bind(next)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: Some(workspace_id),
            actor_user_id: Some(actor),
            action: "agent.version_restored",
            target_type: "agent",
            target_id: Some(agent_id.to_string()),
            metadata: json!({ "restored": version, "version": next }),
        },
        meta,
    )
    .await?;
    let view = load(&mut tx, tenant_id, workspace_id, agent_id, true).await?;
    tx.commit().await?;
    Ok(view)
}

/// A workspace's agents ranked for work needing `input.capabilities` (and a
/// role like `input.role`): agents offering every capability first. Used
/// before setting up a new agent, so existing ones are reused.
///
/// # Errors
/// `NotFound`; `ModuleNotEnabled`; validation errors; database errors.
pub async fn match_agents(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    input: &MatchInput,
) -> Result<Vec<workforce::matching::AgentMatch>, TenancyError> {
    let needed = workforce::normalize_keys(&input.capabilities, workforce::MAX_AGENT_CAPABILITIES)
        .ok_or_else(|| TenancyError::field("capabilities", "invalid"))?;
    let role = match input.role.as_deref() {
        Some(r) => Some(check_text("role", r, ROLE_MAX, false)?).filter(|r| !r.is_empty()),
        None => None,
    };
    if needed.is_empty() && role.is_none() {
        return Err(TenancyError::field("capabilities", "required"));
    }
    let limit = input.limit.unwrap_or(5).clamp(1, 20);
    let (mut tx, _) = open(pool, actor, tenant_id, workspace_id).await?;
    let candidates = candidates(&mut tx, tenant_id, workspace_id).await?;
    tx.commit().await?;
    Ok(workforce::matching::rank(
        &needed,
        role.as_deref(),
        &candidates,
        limit,
    ))
}

/// A workspace's agents as the workforce sees them: current role and
/// capabilities. Inside the caller's transaction.
pub(crate) async fn candidates(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    workspace_id: Uuid,
) -> Result<Vec<workforce::matching::Candidate>, sqlx::Error> {
    let mut departments =
        crate::departments::of_agents(&mut *conn, tenant_id, workspace_id).await?;
    sqlx::query(
        "SELECT a.id, a.name, v.role, v.capability_keys, v.kind
           FROM agents a JOIN agent_versions v ON v.agent_id = a.id AND v.version = a.current_version
          WHERE a.tenant_id = $1 AND a.workspace_id = $2 AND a.run_state <> 'stopped'
          ORDER BY a.name",
    )
    .bind(tenant_id)
    .bind(workspace_id)
    .fetch_all(conn)
    .await?
    .iter()
    .map(|r| {
        let id: Uuid = r.try_get("id")?;
        Ok(workforce::matching::Candidate {
            departments: departments.remove(&id).unwrap_or_default(),
            id,
            name: r.try_get("name")?,
            role: r.try_get("role")?,
            capability_keys: r.try_get("capability_keys")?,
            permanent: r.try_get::<String, _>("kind")? == "permanent",
        })
    })
    .collect()
}

/// The instructions the Agent Factory gives an agent it sets up: who it is,
/// what it is for and what it knows, from the plan's description.
#[must_use]
pub fn factory_instructions(new: &workforce::plan::NewAgent) -> String {
    let mut out = format!("You are {}", new.name.trim());
    if !new.role.trim().is_empty() {
        out.push_str(&format!(", {}", new.role.trim()));
    }
    out.push('.');
    if !new.goal.trim().is_empty() {
        out.push_str(&format!("\n\nYour goal: {}", new.goal.trim()));
    }
    if !new.background.trim().is_empty() {
        out.push_str(&format!("\n\nBackground: {}", new.background.trim()));
    }
    out.push_str(
        "\n\nDo the task you are given carefully and completely. Say clearly what you could not do.",
    );
    out
}

/// The Agent Factory: sets up a new agent for an objective's task, inside
/// the caller's transaction (the caller has checked `agent.manage` and the
/// agents module). A name already used gets " 2", " 3", … Returns the id.
///
/// # Errors
/// Validation errors; `Conflict("agent_exists")` when no free name is
/// found; database errors.
pub(crate) async fn create_for_objective(
    tx: &mut Transaction<'static, Postgres>,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    objective_id: Uuid,
    new: &workforce::plan::NewAgent,
    meta: &RequestMeta,
) -> Result<Uuid, TenancyError> {
    create_configured(
        tx,
        actor,
        tenant_id,
        workspace_id,
        Some(objective_id),
        "factory",
        new,
        meta,
    )
    .await
}

/// Sets up an agent from a description (role, goal, background,
/// capabilities), inside the caller's transaction: the Agent Factory's and
/// the department builder's shared path. A name already used gets " 2", …
///
/// # Errors
/// As [`create_for_objective`].
#[allow(clippy::too_many_arguments)]
pub(crate) async fn create_configured(
    tx: &mut Transaction<'static, Postgres>,
    actor: Uuid,
    tenant_id: Uuid,
    workspace_id: Uuid,
    objective_id: Option<Uuid>,
    source: &'static str,
    new: &workforce::plan::NewAgent,
    meta: &RequestMeta,
) -> Result<Uuid, TenancyError> {
    let instructions = factory_instructions(new);
    let checked = check(&new.name, &new.role, &instructions)?;
    let prof = check_profile(&Profile {
        role: new.role.clone(),
        goal: new.goal.clone(),
        background: new.background.clone(),
        capability_keys: new.capabilities.clone(),
    })?;
    check_capabilities(&mut *tx, &prof.capability_keys, &[]).await?;
    let id = Uuid::now_v7();
    let mut name = checked.name.clone();
    for n in 2..=20 {
        let inserted = sqlx::query(
            "INSERT INTO agents (id, tenant_id, workspace_id, name, description, created_by,
                                 created_for_objective)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (tenant_id, workspace_id, name) DO NOTHING",
        )
        .bind(id)
        .bind(tenant_id)
        .bind(workspace_id)
        .bind(&name)
        .bind(&checked.description)
        .bind(actor)
        .bind(objective_id)
        .execute(&mut **tx)
        .await?
        .rows_affected();
        if inserted == 1 {
            insert_version(
                tx,
                tenant_id,
                id,
                1,
                &checked.instructions,
                None,
                false,
                &[],
                &prof,
                None,
                None,
                actor,
            )
            .await?;
            audit::record(
                tx,
                Event {
                    tenant_id,
                    workspace_id: Some(workspace_id),
                    actor_user_id: Some(actor),
                    action: "agent.created",
                    target_type: "agent",
                    target_id: Some(id.to_string()),
                    metadata: json!({
                        "name": name, "source": source, "objective_id": objective_id,
                        "role": prof.role, "capability_keys": prof.capability_keys,
                    }),
                },
                meta,
            )
            .await?;
            return Ok(id);
        }
        let suffix = format!(" {n}");
        let keep = 100usize.saturating_sub(suffix.chars().count());
        name = checked
            .name
            .chars()
            .take(keep)
            .collect::<String>()
            .trim_end()
            .to_owned()
            + &suffix;
    }
    Err(TenancyError::Conflict("agent_exists"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(r: Result<Checked, TenancyError>) -> (&'static str, &'static str) {
        match r {
            Err(TenancyError::Validation(f)) => (f[0].field, f[0].code),
            Err(other) => panic!("unexpected {other:?}"),
            Ok(_) => panic!("accepted"),
        }
    }

    #[test]
    fn profile_is_trimmed_and_checked() {
        let ok = check_profile(&Profile {
            role: "  Marketing Manager ".into(),
            goal: "Grow sign-ups.\nWeekly.".into(),
            background: String::new(),
            capability_keys: vec![
                "research.web".into(),
                "content.write".into(),
                "content.write".into(),
            ],
        })
        .unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(ok.role, "Marketing Manager");
        assert_eq!(ok.capability_keys, ["content.write", "research.web"]);

        let bad = |p: Profile| match check_profile(&p) {
            Err(TenancyError::Validation(f)) => f[0].field,
            other => panic!("unexpected {other:?}"),
        };
        assert_eq!(
            bad(Profile {
                role: "a\nb".into(),
                ..Profile::default()
            }),
            "role"
        );
        assert_eq!(
            bad(Profile {
                role: "r".repeat(101),
                ..Profile::default()
            }),
            "role"
        );
        assert_eq!(
            bad(Profile {
                goal: "g".repeat(1001),
                ..Profile::default()
            }),
            "goal"
        );
        assert_eq!(
            bad(Profile {
                capability_keys: vec!["Bad Key".into()],
                ..Profile::default()
            }),
            "capability_keys"
        );
        assert_eq!(
            bad(Profile {
                capability_keys: (0..21).map(|i| format!("k{i}")).collect(),
                ..Profile::default()
            }),
            "capability_keys"
        );
    }

    #[test]
    fn input_is_trimmed_and_checked() {
        let ok = check(
            "  Helper ",
            " Answers questions ",
            "  Be kind.\n\tShort answers. ",
        )
        .unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(ok.name, "Helper");
        assert_eq!(ok.description, "Answers questions");
        assert_eq!(ok.instructions, "Be kind.\n\tShort answers.");

        assert_eq!(field(check("", "", "x")), ("name", "invalid"));
        assert_eq!(
            field(check("a", &"d".repeat(501), "x")),
            ("description", "invalid")
        );
        assert_eq!(field(check("a", "", "   ")), ("instructions", "required"));
        assert_eq!(
            field(check("a", "", &"i".repeat(20_001))),
            ("instructions", "too_long")
        );
        assert_eq!(
            field(check("a", "", "bad\u{0}")),
            ("instructions", "invalid")
        );
    }
}
