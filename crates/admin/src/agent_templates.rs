//! Agent templates (roadmap step 4, part B): starting points staff publish
//! to every organization. A template has a name and description in each
//! language, instructions, and optionally a model (none means the default
//! model). Unpublished templates are drafts only staff see. Needs
//! `admin.ai.read` to see, `admin.ai.manage` to change; every change is
//! audited. Organizations copy a template when they create an agent, so
//! later edits don't change existing agents.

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

const NAME_MAX: usize = 80;
const DESCRIPTION_MAX: usize = 400;
const INSTRUCTIONS_MAX: usize = 20_000;

/// A template, as staff see it.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct TemplateView {
    pub id: Uuid,
    #[schema(value_type = Object)]
    pub name: Localized,
    #[schema(value_type = Object)]
    pub description: Localized,
    pub instructions: String,
    /// `None`: the default model.
    pub model_id: Option<Uuid>,
    pub model_name: Option<String>,
    pub published: bool,
    pub sort_order: i32,
    /// Agents created from it, in all organizations.
    pub agent_count: i64,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// A new template, or changes to one.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct TemplateInput {
    #[schema(value_type = Object)]
    pub name: Localized,
    #[serde(default)]
    #[schema(value_type = Object)]
    pub description: Localized,
    pub instructions: String,
    #[serde(default)]
    pub model_id: Option<Uuid>,
    #[serde(default)]
    pub published: bool,
    #[serde(default)]
    pub sort_order: i32,
}

struct Checked {
    name: Localized,
    description: Localized,
    instructions: String,
}

fn check_instructions(text: &str) -> Result<String, AdminError> {
    let text = text.trim();
    let bad = text.is_empty()
        || text.chars().count() > INSTRUCTIONS_MAX
        || text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'));
    if bad {
        return Err(AdminError::Validation {
            field: "instructions",
            code: "invalid",
        });
    }
    Ok(text.to_owned())
}

async fn check(conn: &mut PgConnection, input: &TemplateInput) -> Result<Checked, AdminError> {
    let instructions = check_instructions(&input.instructions)?;
    let name = check_localized(conn, "name", &input.name, NAME_MAX, true).await?;
    let description = check_localized(
        conn,
        "description",
        &input.description,
        DESCRIPTION_MAX,
        false,
    )
    .await?;
    if let Some(model) = input.model_id {
        let enabled: Option<bool> =
            sqlx::query_scalar("SELECT enabled FROM ai_models WHERE id = $1 AND kind = 'chat'")
                .bind(model)
                .fetch_optional(&mut *conn)
                .await?;
        if enabled != Some(true) {
            return Err(AdminError::Validation {
                field: "model_id",
                code: "invalid",
            });
        }
    }
    Ok(Checked {
        name,
        description,
        instructions,
    })
}

macro_rules! template_select {
    ($tail:literal) => {
        concat!(
            "SELECT t.id, t.name, t.description, t.instructions, t.model_id, m.name AS model_name,
                    t.published, t.sort_order, t.updated_at,
                    (SELECT count(DISTINCT v.agent_id) FROM agent_versions v WHERE v.template_id = t.id) AS agent_count
               FROM agent_templates t LEFT JOIN ai_models m ON m.id = t.model_id ",
            $tail
        )
    };
}

fn view(r: &PgRow) -> Result<TemplateView, sqlx::Error> {
    Ok(TemplateView {
        id: r.try_get("id")?,
        name: localized(r.try_get("name")?),
        description: localized(r.try_get("description")?),
        instructions: r.try_get("instructions")?,
        model_id: r.try_get("model_id")?,
        model_name: r.try_get("model_name")?,
        published: r.try_get("published")?,
        sort_order: r.try_get("sort_order")?,
        agent_count: r.try_get("agent_count")?,
        updated_at: r.try_get("updated_at")?,
    })
}

/// Every template, in order.
///
/// # Errors
/// `Forbidden` without `admin.ai.read`; database errors.
pub async fn list(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<Vec<TemplateView>, AdminError> {
    access.require(AdminPermission::AiRead)?;
    let rows = sqlx::query(template_select!("ORDER BY t.sort_order, t.created_at"))
        .fetch_all(conn)
        .await?;
    Ok(rows.iter().map(view).collect::<Result<_, _>>()?)
}

/// One template.
///
/// # Errors
/// `Forbidden`, `NotFound`; database errors.
pub async fn get(
    conn: &mut PgConnection,
    access: &PlatformAccess,
    id: Uuid,
) -> Result<TemplateView, AdminError> {
    access.require(AdminPermission::AiRead)?;
    let row = sqlx::query(template_select!("WHERE t.id = $1"))
        .bind(id)
        .fetch_optional(conn)
        .await?
        .ok_or(AdminError::NotFound)?;
    Ok(view(&row)?)
}

/// Adds a template.
///
/// # Errors
/// `Forbidden` without `admin.ai.manage`; `Validation`; database errors.
pub async fn create(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    input: &TemplateInput,
    meta: &RequestMeta,
) -> Result<Uuid, AdminError> {
    access.require(AdminPermission::AiManage)?;
    let c = check(tx, input).await?;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO agent_templates (id, name, description, instructions, model_id, published, sort_order, updated_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(id)
    .bind(json!(c.name))
    .bind(json!(c.description))
    .bind(&c.instructions)
    .bind(input.model_id)
    .bind(input.published)
    .bind(input.sort_order)
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "agent_template.created",
        ("agent_template", &id.to_string()),
        json!({ "name": c.name, "model_id": input.model_id, "published": input.published }),
        meta,
    )
    .await?;
    Ok(id)
}

/// Changes a template. Agents already made from it keep their copy.
///
/// # Errors
/// As [`create`], plus `NotFound`.
pub async fn update(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    id: Uuid,
    input: &TemplateInput,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::AiManage)?;
    let before: Option<bool> =
        sqlx::query_scalar("SELECT published FROM agent_templates WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?;
    let before = before.ok_or(AdminError::NotFound)?;
    let c = check(tx, input).await?;
    sqlx::query(
        "UPDATE agent_templates SET name = $2, description = $3, instructions = $4, model_id = $5,
                published = $6, sort_order = $7, updated_at = now(), updated_by = $8
          WHERE id = $1",
    )
    .bind(id)
    .bind(json!(c.name))
    .bind(json!(c.description))
    .bind(&c.instructions)
    .bind(input.model_id)
    .bind(input.published)
    .bind(input.sort_order)
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "agent_template.updated",
        ("agent_template", &id.to_string()),
        json!({
            "name": c.name, "model_id": input.model_id,
            "published": { "from": before, "to": input.published },
        }),
        meta,
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instructions_are_checked() {
        assert_eq!(
            check_instructions("  Be brief.\n\tCite sources. ").ok(),
            Some("Be brief.\n\tCite sources.".to_owned())
        );
        assert!(check_instructions("   ").is_err());
        assert!(check_instructions("bad\u{7}").is_err());
        assert!(check_instructions(&"x".repeat(20_001)).is_err());
    }
}
