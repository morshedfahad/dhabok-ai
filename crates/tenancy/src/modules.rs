//! Modules an organization can use (roadmap step 3).
//!
//! A module is enabled for an organization when this version ships it, staff
//! have it switched on (`available`), and the organization has it through a
//! bundle or on its own. Features check [`require_module`] on the server;
//! hiding a menu entry is only a convenience.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool, Row as _};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::access::Permission;
use crate::context;
use crate::error::TenancyError;
use crate::tenants::require_member;

/// Module keys, as in the `modules` table.
pub mod keys {
    pub const AGENTS: &str = "agents";
    pub const KNOWLEDGE: &str = "knowledge";
    pub const WORKFLOWS: &str = "workflows";
    pub const TOOLS: &str = "tools";
    pub const MONITORING: &str = "monitoring";
    pub const WORKFORCE: &str = "workforce";
    pub const MARKETS: &str = "markets";
    pub const SOCIAL: &str = "social";
    pub const SHOP: &str = "shop";
}

/// Text in several languages: language code to text. Readers fall back to
/// the site's default language.
pub type Localized = BTreeMap<String, String>;

/// Enabled modules of one organization, sorted. Runs inside a transaction
/// scoped to that organization. AI Workforce brings Agents with it.
///
/// # Errors
/// Returns a database error.
pub async fn enabled(conn: &mut PgConnection, tenant_id: Uuid) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "WITH given AS (
             SELECT tm.module_key AS key FROM tenant_modules tm WHERE tm.tenant_id = $1
             UNION
             SELECT bm.module_key FROM tenant_bundles tb
               JOIN bundle_modules bm ON bm.bundle_id = tb.bundle_id
              WHERE tb.tenant_id = $1)
         SELECT m.key FROM modules m
          WHERE m.shipped AND m.available
            AND (m.key IN (SELECT key FROM given)
                 -- The AI Workforce builds its team from agents, so it
                 -- brings the Agents module with it.
                 OR (m.key = 'agents' AND 'workforce' IN (SELECT key FROM given)))
          ORDER BY m.sort_order, m.key",
    )
    .bind(tenant_id)
    .fetch_all(conn)
    .await
}

/// Refuses with `ModuleNotEnabled` unless the organization can use `module`.
/// Call it in every operation that belongs to a module.
///
/// # Errors
/// `ModuleNotEnabled`; database errors.
pub async fn require_module(
    conn: &mut PgConnection,
    tenant_id: Uuid,
    module: &'static str,
) -> Result<(), TenancyError> {
    if enabled(conn, tenant_id).await?.iter().any(|k| k == module) {
        Ok(())
    } else {
        Err(TenancyError::ModuleNotEnabled(module))
    }
}

/// A bundle, as members see it.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct BundleRef {
    pub key: String,
    #[schema(value_type = Object)]
    pub name: Localized,
}

/// One module of the catalogue, and whether this organization has it.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct ModuleView {
    pub key: String,
    #[schema(value_type = Object)]
    pub name: Localized,
    #[schema(value_type = Object)]
    pub description: Localized,
    pub enabled: bool,
    /// The organization's bundles that include it.
    pub bundles: Vec<BundleRef>,
    /// Given on its own, outside a bundle.
    pub direct: bool,
}

/// What an organization's modules page shows.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct TenantModules {
    /// The organization's bundles.
    pub bundles: Vec<BundleRef>,
    /// Every module this version offers, in catalogue order.
    pub modules: Vec<ModuleView>,
}

fn localized(value: serde_json::Value) -> Localized {
    serde_json::from_value(value).unwrap_or_default()
}

/// The organization's bundles and the module catalogue. Any member may look.
///
/// # Errors
/// `NotFound` for non-members; database errors.
pub async fn list(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<TenantModules, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    require_member(&mut tx, tenant_id, actor).await?;
    let bundle_rows = sqlx::query(
        "SELECT b.id, b.key, b.name FROM tenant_bundles tb JOIN bundles b ON b.id = tb.bundle_id
          WHERE tb.tenant_id = $1 ORDER BY b.sort_order, b.key",
    )
    .bind(tenant_id)
    .fetch_all(&mut *tx)
    .await?;
    let mut bundles = Vec::with_capacity(bundle_rows.len());
    let mut bundle_ids = Vec::with_capacity(bundle_rows.len());
    for r in &bundle_rows {
        bundle_ids.push(r.try_get::<Uuid, _>("id")?);
        bundles.push(BundleRef {
            key: r.try_get("key")?,
            name: localized(r.try_get("name")?),
        });
    }
    let membership: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT bundle_id, module_key FROM bundle_modules WHERE bundle_id = ANY($1)",
    )
    .bind(&bundle_ids)
    .fetch_all(&mut *tx)
    .await?;
    let direct: Vec<String> =
        sqlx::query_scalar("SELECT module_key FROM tenant_modules WHERE tenant_id = $1")
            .bind(tenant_id)
            .fetch_all(&mut *tx)
            .await?;
    let rows = sqlx::query(
        "SELECT key, name, description, available FROM modules
          WHERE shipped ORDER BY sort_order, key",
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let mut modules = Vec::with_capacity(rows.len());
    for r in &rows {
        let key: String = r.try_get("key")?;
        let via: Vec<BundleRef> = bundle_ids
            .iter()
            .zip(&bundles)
            .filter(|(id, _)| membership.iter().any(|(b, m)| b == *id && *m == key))
            .map(|(_, b)| b.clone())
            .collect();
        let is_direct = direct.contains(&key);
        let available: bool = r.try_get("available")?;
        modules.push(ModuleView {
            enabled: available && (is_direct || !via.is_empty()),
            name: localized(r.try_get("name")?),
            description: localized(r.try_get("description")?),
            bundles: via,
            direct: is_direct,
            key,
        });
    }
    // AI Workforce brings Agents with it (as in [`enabled`]).
    if modules.iter().any(|m| m.key == "workforce" && m.enabled) {
        for m in modules.iter_mut().filter(|m| m.key == "agents") {
            m.enabled = true;
        }
    }
    Ok(TenantModules { bundles, modules })
}

/// One entry of an organization's menu.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct NavEntry {
    /// `workspaces`, `members`, `modules`, `audit`, or `module:<key>`.
    pub key: String,
}

/// The organization's menu, built on the server from the caller's
/// permissions and the organization's modules. The apps show the entries
/// they have pages for.
///
/// # Errors
/// `NotFound` for non-members; database errors.
pub async fn navigation(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<Vec<NavEntry>, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    let modules = enabled(&mut tx, tenant_id).await?;
    tx.commit().await?;
    // Members: anyone who may see members somewhere (`None` means everywhere).
    let members = access
        .workspaces_with(Permission::MemberRead)
        .is_none_or(|ws| !ws.is_empty());
    Ok(menu(
        members,
        access.can_tenant_wide(Permission::BillingRead),
        access.can_tenant_wide(Permission::AuditRead),
        &modules,
    ))
}

fn menu(members: bool, credits: bool, audit: bool, modules: &[String]) -> Vec<NavEntry> {
    let entry = |key: &str| NavEntry {
        key: key.to_owned(),
    };
    let mut out = vec![entry("workspaces")];
    out.extend(modules.iter().map(|m| entry(&format!("module:{m}"))));
    if members {
        out.push(entry("members"));
    }
    out.push(entry("modules"));
    if credits {
        out.push(entry("credits"));
    }
    if audit {
        out.push(entry("audit"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_follows_permissions_and_modules() {
        let keys = |m: Vec<NavEntry>| m.into_iter().map(|e| e.key).collect::<Vec<_>>();
        assert_eq!(
            keys(menu(true, true, true, &["agents".to_owned()])),
            [
                "workspaces",
                "module:agents",
                "members",
                "modules",
                "credits",
                "audit"
            ]
        );
        assert_eq!(
            keys(menu(false, false, false, &[])),
            ["workspaces", "modules"]
        );
    }
}
