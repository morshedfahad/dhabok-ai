//! Workflow templates (roadmap step 7, part B): ready-made workflows staff
//! publish to every organization. A template has a name and description in
//! each language and its steps; a step can suggest an agent template, so an
//! organization's agent made from it is picked for the step. Organizations
//! copy a template when they create a workflow, so later edits don't change
//! their workflows. Unpublished templates are drafts only staff see. Needs
//! `admin.ai.read` to see, `admin.ai.manage` to change; changes are audited.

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
const INSTRUCTION_MAX: usize = 4000;
/// The most steps a template may have (organizations' own limit applies
/// when they save the workflow).
pub const MAX_STEPS: usize = 50;

/// A template step.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TemplateStep {
    pub instruction: String,
    /// The agent template the step is written for, if any.
    #[serde(default)]
    pub agent_template_id: Option<Uuid>,
}

/// A workflow template, as staff see it.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct WorkflowTemplateView {
    pub id: Uuid,
    #[schema(value_type = Object)]
    pub name: Localized,
    #[schema(value_type = Object)]
    pub description: Localized,
    pub steps: Vec<TemplateStep>,
    pub published: bool,
    pub sort_order: i32,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}

/// A new template, or changes to one.
#[derive(Clone, Debug, Default, Deserialize, ToSchema)]
pub struct WorkflowTemplateInput {
    #[schema(value_type = Object)]
    pub name: Localized,
    #[serde(default)]
    #[schema(value_type = Object)]
    pub description: Localized,
    pub steps: Vec<TemplateStep>,
    #[serde(default)]
    pub published: bool,
    #[serde(default)]
    pub sort_order: i32,
}

fn invalid(field: &'static str) -> AdminError {
    AdminError::Validation {
        field,
        code: "invalid",
    }
}

fn check_steps(steps: &[TemplateStep]) -> Result<Vec<TemplateStep>, AdminError> {
    if steps.is_empty() || steps.len() > MAX_STEPS {
        return Err(invalid("steps"));
    }
    steps
        .iter()
        .map(|s| {
            let text = s.instruction.trim();
            if text.is_empty()
                || text.chars().count() > INSTRUCTION_MAX
                || text
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
            {
                return Err(invalid("steps"));
            }
            Ok(TemplateStep {
                instruction: text.to_owned(),
                agent_template_id: s.agent_template_id,
            })
        })
        .collect()
}

struct Checked {
    name: Localized,
    description: Localized,
    steps: Vec<TemplateStep>,
}

async fn check(
    conn: &mut PgConnection,
    input: &WorkflowTemplateInput,
) -> Result<Checked, AdminError> {
    let steps = check_steps(&input.steps)?;
    let name = check_localized(conn, "name", &input.name, NAME_MAX, true).await?;
    let description = check_localized(
        conn,
        "description",
        &input.description,
        DESCRIPTION_MAX,
        false,
    )
    .await?;
    let mut ids: Vec<Uuid> = steps.iter().filter_map(|s| s.agent_template_id).collect();
    ids.sort_unstable();
    ids.dedup();
    if !ids.is_empty() {
        let found: i64 =
            sqlx::query_scalar("SELECT count(*) FROM agent_templates WHERE id = ANY($1)")
                .bind(&ids)
                .fetch_one(&mut *conn)
                .await?;
        if found != i64::try_from(ids.len()).unwrap_or(0) {
            return Err(invalid("steps"));
        }
    }
    Ok(Checked {
        name,
        description,
        steps,
    })
}

const SELECT: &str = "SELECT id, name, description, steps, published, sort_order, updated_at
   FROM workflow_templates ";

fn view(r: &PgRow) -> Result<WorkflowTemplateView, sqlx::Error> {
    let steps: sqlx::types::Json<Vec<TemplateStep>> = r.try_get("steps")?;
    Ok(WorkflowTemplateView {
        id: r.try_get("id")?,
        name: localized(r.try_get("name")?),
        description: localized(r.try_get("description")?),
        steps: steps.0,
        published: r.try_get("published")?,
        sort_order: r.try_get("sort_order")?,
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
) -> Result<Vec<WorkflowTemplateView>, AdminError> {
    access.require(AdminPermission::AiRead)?;
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
        "{SELECT} ORDER BY sort_order, created_at"
    )))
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
) -> Result<WorkflowTemplateView, AdminError> {
    access.require(AdminPermission::AiRead)?;
    let row = sqlx::query(sqlx::AssertSqlSafe(format!("{SELECT} WHERE id = $1")))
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
    input: &WorkflowTemplateInput,
    meta: &RequestMeta,
) -> Result<Uuid, AdminError> {
    access.require(AdminPermission::AiManage)?;
    let c = check(tx, input).await?;
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO workflow_templates (id, name, description, steps, published, sort_order, updated_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(json!(c.name))
    .bind(json!(c.description))
    .bind(json!(c.steps))
    .bind(input.published)
    .bind(input.sort_order)
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "workflow_template.created",
        ("workflow_template", &id.to_string()),
        json!({ "name": c.name, "steps": c.steps.len(), "published": input.published }),
        meta,
    )
    .await?;
    Ok(id)
}

/// Changes a template. Workflows already made from it keep their copy.
///
/// # Errors
/// As [`create`], plus `NotFound`.
pub async fn update(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    id: Uuid,
    input: &WorkflowTemplateInput,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::AiManage)?;
    let before: Option<bool> =
        sqlx::query_scalar("SELECT published FROM workflow_templates WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?;
    let before = before.ok_or(AdminError::NotFound)?;
    let c = check(tx, input).await?;
    sqlx::query(
        "UPDATE workflow_templates SET name = $2, description = $3, steps = $4, published = $5,
                sort_order = $6, updated_at = now(), updated_by = $7
          WHERE id = $1",
    )
    .bind(id)
    .bind(json!(c.name))
    .bind(json!(c.description))
    .bind(json!(c.steps))
    .bind(input.published)
    .bind(input.sort_order)
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "workflow_template.updated",
        ("workflow_template", &id.to_string()),
        json!({
            "name": c.name, "steps": c.steps.len(),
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

    fn step(text: &str) -> TemplateStep {
        TemplateStep {
            instruction: text.to_owned(),
            agent_template_id: None,
        }
    }

    #[test]
    fn steps_are_checked() {
        assert_eq!(
            check_steps(&[step("  Draft {{input}} ")]).ok(),
            Some(vec![step("Draft {{input}}")])
        );
        assert!(check_steps(&[]).is_err());
        assert!(check_steps(&[step("  ")]).is_err());
        assert!(check_steps(&[step("bad\u{7}")]).is_err());
        assert!(check_steps(&vec![step("x"); MAX_STEPS + 1]).is_err());
    }
}
