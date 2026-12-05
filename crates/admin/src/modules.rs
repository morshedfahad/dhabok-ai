//! Modules, bundles, and what each organization has (roadmap step 3).
//!
//! Module keys come with the code (migrations); staff edit their names,
//! descriptions, order and on/off switch. Bundles are made here. Giving
//! bundles or single modules to an organization needs
//! `admin.tenants.manage`; the catalogue and bundles need `admin.modules.*`.
//! Every change is audited.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgConnection, Postgres, Row as _, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::RequestMeta;
use crate::access::{AdminPermission, PlatformAccess};
use crate::audit::{self, Actor};
use crate::error::AdminError;

/// Text per language code.
pub type Localized = BTreeMap<String, String>;

const NAME_MAX: usize = 80;
const DESCRIPTION_MAX: usize = 400;

pub(crate) fn localized(value: serde_json::Value) -> Localized {
    serde_json::from_value(value).unwrap_or_default()
}

/// Checks text per language: known language codes only, trimmed, within
/// `max` characters, and (when `required`) present for the default language.
/// Empty entries are dropped.
pub(crate) async fn check_localized(
    conn: &mut PgConnection,
    field: &'static str,
    value: &Localized,
    max: usize,
    required: bool,
) -> Result<Localized, AdminError> {
    let invalid = || AdminError::Validation {
        field,
        code: "invalid",
    };
    let codes: Vec<(String, bool)> = sqlx::query_as("SELECT code, is_default FROM locales")
        .fetch_all(&mut *conn)
        .await?;
    let mut out = Localized::new();
    for (code, text) in value {
        if !codes.iter().any(|(c, _)| c == code) {
            return Err(invalid());
        }
        let text = text.trim();
        if text.chars().count() > max || text.chars().any(char::is_control) {
            return Err(invalid());
        }
        if !text.is_empty() {
            out.insert(code.clone(), text.to_owned());
        }
    }
    let default = codes.iter().find(|(_, d)| *d).map(|(c, _)| c.as_str());
    if required && default.is_none_or(|d| !out.contains_key(d)) {
        return Err(AdminError::Validation {
            field,
            code: "missing_default_language",
        });
    }
    Ok(out)
}

// ---------- modules ----------

/// A module, as staff see it.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct AdminModuleView {
    pub key: String,
    #[schema(value_type = Object)]
    pub name: Localized,
    #[schema(value_type = Object)]
    pub description: Localized,
    /// This version contains the module's code.
    pub shipped: bool,
    /// Switched on: organizations that have it can use it.
    pub available: bool,
    pub sort_order: i32,
    /// Organizations that have it, through a bundle or on its own.
    pub tenant_count: i64,
}

/// The module catalogue, in order.
///
/// # Errors
/// `Forbidden` without `admin.modules.read`; database errors.
pub async fn list_modules(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<Vec<AdminModuleView>, AdminError> {
    access.require(AdminPermission::ModulesRead)?;
    let rows = sqlx::query(
        "SELECT m.key, m.name, m.description, m.shipped, m.available, m.sort_order,
                (SELECT count(DISTINCT t.id) FROM tenants t
                  WHERE EXISTS (SELECT 1 FROM tenant_modules tm
                                 WHERE tm.tenant_id = t.id AND tm.module_key = m.key)
                     OR EXISTS (SELECT 1 FROM tenant_bundles tb
                                  JOIN bundle_modules bm ON bm.bundle_id = tb.bundle_id
                                 WHERE tb.tenant_id = t.id AND bm.module_key = m.key)
                ) AS tenant_count
           FROM modules m ORDER BY m.sort_order, m.key",
    )
    .fetch_all(&mut *conn)
    .await?;
    rows.iter()
        .map(|r| {
            Ok(AdminModuleView {
                key: r.try_get("key")?,
                name: localized(r.try_get("name")?),
                description: localized(r.try_get("description")?),
                shipped: r.try_get("shipped")?,
                available: r.try_get("available")?,
                sort_order: r.try_get("sort_order")?,
                tenant_count: r.try_get("tenant_count")?,
            })
        })
        .collect()
}

/// A change to a module.
#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct ModuleUpdate {
    #[schema(value_type = Object)]
    pub name: Localized,
    #[schema(value_type = Object)]
    pub description: Localized,
    pub available: bool,
    pub sort_order: i32,
}

/// Edits a module. Needs `admin.modules.manage`.
///
/// # Errors
/// `Forbidden`; `NotFound`; `Validation` on `name` or `description`;
/// database errors.
pub async fn update_module(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    key: &str,
    change: &ModuleUpdate,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::ModulesManage)?;
    let name = check_localized(tx, "name", &change.name, NAME_MAX, true).await?;
    let description = check_localized(
        tx,
        "description",
        &change.description,
        DESCRIPTION_MAX,
        false,
    )
    .await?;
    let before: Option<bool> =
        sqlx::query_scalar("SELECT available FROM modules WHERE key = $1 FOR UPDATE")
            .bind(key)
            .fetch_optional(&mut **tx)
            .await?;
    let before = before.ok_or(AdminError::NotFound)?;
    sqlx::query(
        "UPDATE modules SET name = $2, description = $3, available = $4, sort_order = $5,
                updated_at = now(), updated_by = $6
          WHERE key = $1",
    )
    .bind(key)
    .bind(json!(name))
    .bind(json!(description))
    .bind(change.available)
    .bind(change.sort_order)
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "module.updated",
        ("module", key),
        json!({ "available": { "from": before, "to": change.available }, "name": name }),
        meta,
    )
    .await?;
    Ok(())
}

// ---------- bundles ----------

/// A bundle, as staff see it.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct BundleView {
    pub id: Uuid,
    pub key: String,
    #[schema(value_type = Object)]
    pub name: Localized,
    #[schema(value_type = Object)]
    pub description: Localized,
    /// `active` or `archived`.
    pub status: String,
    /// Given to every new organization.
    pub is_default: bool,
    pub sort_order: i32,
    /// Module keys, in catalogue order.
    pub modules: Vec<String>,
    /// Organizations that have it.
    pub tenant_count: i64,
}

/// The bundle columns, as a literal so queries stay static strings.
macro_rules! bundle_select {
    () => {
        "SELECT b.id, b.key, b.name, b.description, b.status, b.is_default, b.sort_order,
        coalesce((SELECT array_agg(bm.module_key ORDER BY m.sort_order, m.key)
                    FROM bundle_modules bm JOIN modules m ON m.key = bm.module_key
                   WHERE bm.bundle_id = b.id), '{}') AS modules,
        (SELECT count(*) FROM tenant_bundles tb WHERE tb.bundle_id = b.id) AS tenant_count
   FROM bundles b"
    };
}

fn bundle_view(r: &sqlx::postgres::PgRow) -> Result<BundleView, sqlx::Error> {
    Ok(BundleView {
        id: r.try_get("id")?,
        key: r.try_get("key")?,
        name: localized(r.try_get("name")?),
        description: localized(r.try_get("description")?),
        status: r.try_get("status")?,
        is_default: r.try_get("is_default")?,
        sort_order: r.try_get("sort_order")?,
        modules: r.try_get("modules")?,
        tenant_count: r.try_get("tenant_count")?,
    })
}

/// Every bundle: active ones first, then in order.
///
/// # Errors
/// `Forbidden` without `admin.modules.read`; database errors.
pub async fn list_bundles(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<Vec<BundleView>, AdminError> {
    access.require(AdminPermission::ModulesRead)?;
    let rows = sqlx::query(concat!(
        bundle_select!(),
        " ORDER BY b.status = 'archived', b.sort_order, b.key"
    ))
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows.iter().map(bundle_view).collect::<Result<_, _>>()?)
}

/// One bundle.
///
/// # Errors
/// `Forbidden`; `NotFound`; database errors.
pub async fn get_bundle(
    conn: &mut PgConnection,
    access: &PlatformAccess,
    id: Uuid,
) -> Result<BundleView, AdminError> {
    access.require(AdminPermission::ModulesRead)?;
    let row = sqlx::query(concat!(bundle_select!(), " WHERE b.id = $1"))
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(AdminError::NotFound)?;
    Ok(bundle_view(&row)?)
}

/// A new bundle, or a change to one (`key` is set only on creation).
#[derive(Clone, Debug, Deserialize, ToSchema)]
pub struct BundleInput {
    /// Short address-safe name, like `starter`. Fixed once created.
    pub key: Option<String>,
    #[schema(value_type = Object)]
    pub name: Localized,
    #[schema(value_type = Object)]
    #[serde(default)]
    pub description: Localized,
    pub modules: Vec<String>,
    #[serde(default)]
    pub is_default: bool,
    /// `active` (default) or `archived`.
    pub status: Option<String>,
    #[serde(default)]
    pub sort_order: i32,
}

fn valid_key(key: &str) -> bool {
    let bytes = key.as_bytes();
    (1..=40).contains(&key.len())
        && bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
        && bytes.first().is_some_and(|b| *b != b'-')
        && bytes.last().is_some_and(|b| *b != b'-')
}

struct CheckedBundle {
    name: Localized,
    description: Localized,
    modules: Vec<String>,
    status: &'static str,
}

async fn check_bundle(
    conn: &mut PgConnection,
    input: &BundleInput,
) -> Result<CheckedBundle, AdminError> {
    let name = check_localized(&mut *conn, "name", &input.name, NAME_MAX, true).await?;
    let description = check_localized(
        &mut *conn,
        "description",
        &input.description,
        DESCRIPTION_MAX,
        false,
    )
    .await?;
    let status = match input.status.as_deref() {
        None | Some("active") => "active",
        Some("archived") => "archived",
        Some(_) => {
            return Err(AdminError::Validation {
                field: "status",
                code: "invalid",
            });
        }
    };
    if status == "archived" && input.is_default {
        return Err(AdminError::Validation {
            field: "is_default",
            code: "archived",
        });
    }
    let mut modules = input.modules.clone();
    modules.sort();
    modules.dedup();
    let known: i64 = sqlx::query_scalar("SELECT count(*) FROM modules WHERE key = ANY($1)")
        .bind(&modules)
        .fetch_one(&mut *conn)
        .await?;
    if usize::try_from(known).ok() != Some(modules.len()) {
        return Err(AdminError::Validation {
            field: "modules",
            code: "invalid",
        });
    }
    Ok(CheckedBundle {
        name,
        description,
        modules,
        status,
    })
}

async fn set_bundle_modules(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    modules: &[String],
) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM bundle_modules WHERE bundle_id = $1")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    sqlx::query("INSERT INTO bundle_modules (bundle_id, module_key) SELECT $1, unnest($2::text[])")
        .bind(id)
        .bind(modules)
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Creates a bundle. Needs `admin.modules.manage`.
///
/// # Errors
/// `Forbidden`; `Validation` on `key`, `name`, `description`, `modules`,
/// `status` or `is_default`; `Conflict("key_taken")`; database errors.
pub async fn create_bundle(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    input: &BundleInput,
    meta: &RequestMeta,
) -> Result<Uuid, AdminError> {
    access.require(AdminPermission::ModulesManage)?;
    let key = input.key.as_deref().map(str::trim).unwrap_or_default();
    if !valid_key(key) {
        return Err(AdminError::Validation {
            field: "key",
            code: "invalid",
        });
    }
    let b = check_bundle(tx, input).await?;
    let id = Uuid::now_v7();
    let inserted = sqlx::query(
        "INSERT INTO bundles (id, key, name, description, status, is_default, sort_order, updated_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) ON CONFLICT (key) DO NOTHING",
    )
    .bind(id)
    .bind(key)
    .bind(json!(b.name))
    .bind(json!(b.description))
    .bind(b.status)
    .bind(input.is_default)
    .bind(input.sort_order)
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if inserted == 0 {
        return Err(AdminError::Conflict("key_taken"));
    }
    set_bundle_modules(tx, id, &b.modules).await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "bundle.created",
        ("bundle", &id.to_string()),
        json!({ "key": key, "modules": b.modules, "is_default": input.is_default }),
        meta,
    )
    .await?;
    Ok(id)
}

/// Changes a bundle; organizations that have it get the new set of modules
/// at once. Needs `admin.modules.manage`.
///
/// # Errors
/// `Forbidden`; `NotFound`; `Validation`; database errors.
pub async fn update_bundle(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    id: Uuid,
    input: &BundleInput,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::ModulesManage)?;
    let b = check_bundle(tx, input).await?;
    let before: Option<Vec<String>> = sqlx::query_scalar(
        "SELECT coalesce((SELECT array_agg(module_key ORDER BY module_key) FROM bundle_modules
                           WHERE bundle_id = b.id), '{}')
           FROM bundles b WHERE b.id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?;
    let before = before.ok_or(AdminError::NotFound)?;
    sqlx::query(
        "UPDATE bundles SET name = $2, description = $3, status = $4, is_default = $5,
                sort_order = $6, updated_at = now(), updated_by = $7
          WHERE id = $1",
    )
    .bind(id)
    .bind(json!(b.name))
    .bind(json!(b.description))
    .bind(b.status)
    .bind(input.is_default)
    .bind(input.sort_order)
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?;
    set_bundle_modules(tx, id, &b.modules).await?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "bundle.updated",
        ("bundle", &id.to_string()),
        json!({
            "modules": { "from": before, "to": b.modules },
            "status": b.status,
            "is_default": input.is_default,
        }),
        meta,
    )
    .await?;
    Ok(())
}

// ---------- organizations ----------

/// A bundle an organization has.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct TenantBundle {
    pub id: Uuid,
    pub key: String,
    #[schema(value_type = Object)]
    pub name: Localized,
    /// `default` (at sign-up) or `staff`.
    pub source: String,
    #[serde(with = "time::serde::rfc3339")]
    pub since: OffsetDateTime,
}

/// A module an organization has on its own.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct TenantModule {
    pub key: String,
    pub source: String,
    #[serde(with = "time::serde::rfc3339")]
    pub since: OffsetDateTime,
}

/// The organization, for the page heading.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct TenantSummary {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    pub status: String,
}

/// What an organization has.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct TenantModulesView {
    pub tenant: TenantSummary,
    pub bundles: Vec<TenantBundle>,
    pub modules: Vec<TenantModule>,
    /// Modules it can use now: shipped, switched on, and reached either way.
    pub enabled: Vec<String>,
}

async fn tenant_exists(conn: &mut PgConnection, tenant_id: Uuid) -> Result<(), AdminError> {
    let found: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tenants WHERE id = $1)")
        .bind(tenant_id)
        .fetch_one(conn)
        .await?;
    if found {
        Ok(())
    } else {
        Err(AdminError::NotFound)
    }
}

/// An organization's bundles and modules.
///
/// # Errors
/// `Forbidden` without `admin.tenants.read`; `NotFound`; database errors.
pub async fn tenant_modules(
    conn: &mut PgConnection,
    access: &PlatformAccess,
    tenant_id: Uuid,
) -> Result<TenantModulesView, AdminError> {
    access.require(AdminPermission::TenantsRead)?;
    let tenant = sqlx::query("SELECT id, name, slug, status FROM tenants WHERE id = $1")
        .bind(tenant_id)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(AdminError::NotFound)?;
    let tenant = TenantSummary {
        id: tenant.try_get("id")?,
        name: tenant.try_get("name")?,
        slug: tenant.try_get("slug")?,
        status: tenant.try_get("status")?,
    };
    let bundles = sqlx::query(
        "SELECT b.id, b.key, b.name, tb.source, tb.created_at
           FROM tenant_bundles tb JOIN bundles b ON b.id = tb.bundle_id
          WHERE tb.tenant_id = $1 ORDER BY b.sort_order, b.key",
    )
    .bind(tenant_id)
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(|r| {
        Ok(TenantBundle {
            id: r.try_get("id")?,
            key: r.try_get("key")?,
            name: localized(r.try_get("name")?),
            source: r.try_get("source")?,
            since: r.try_get("created_at")?,
        })
    })
    .collect::<Result<Vec<_>, sqlx::Error>>()?;
    let modules = sqlx::query(
        "SELECT tm.module_key, tm.source, tm.created_at
           FROM tenant_modules tm JOIN modules m ON m.key = tm.module_key
          WHERE tm.tenant_id = $1 ORDER BY m.sort_order, m.key",
    )
    .bind(tenant_id)
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(|r| {
        Ok(TenantModule {
            key: r.try_get("module_key")?,
            source: r.try_get("source")?,
            since: r.try_get("created_at")?,
        })
    })
    .collect::<Result<Vec<_>, sqlx::Error>>()?;
    let enabled: Vec<String> = sqlx::query_scalar(
        "SELECT m.key FROM modules m
          WHERE m.shipped AND m.available
            AND (EXISTS (SELECT 1 FROM tenant_modules tm
                          WHERE tm.tenant_id = $1 AND tm.module_key = m.key)
                 OR EXISTS (SELECT 1 FROM tenant_bundles tb
                              JOIN bundle_modules bm ON bm.bundle_id = tb.bundle_id
                             WHERE tb.tenant_id = $1 AND bm.module_key = m.key))
          ORDER BY m.sort_order, m.key",
    )
    .bind(tenant_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(TenantModulesView {
        tenant,
        bundles,
        modules,
        enabled,
    })
}

/// Gives an organization a bundle. Archived bundles can't be given.
/// Needs `admin.tenants.manage`.
///
/// # Errors
/// `Forbidden`; `NotFound` (organization or bundle);
/// `Conflict("bundle_archived")`; database errors.
pub async fn grant_bundle(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    tenant_id: Uuid,
    bundle_id: Uuid,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::TenantsManage)?;
    tenant_exists(tx, tenant_id).await?;
    let status: Option<(String, String)> =
        sqlx::query_as("SELECT key, status FROM bundles WHERE id = $1")
            .bind(bundle_id)
            .fetch_optional(&mut **tx)
            .await?;
    let (key, status) = status.ok_or(AdminError::NotFound)?;
    if status != "active" {
        return Err(AdminError::Conflict("bundle_archived"));
    }
    let added = sqlx::query(
        "INSERT INTO tenant_bundles (tenant_id, bundle_id, source, created_by)
         VALUES ($1, $2, 'staff', $3) ON CONFLICT DO NOTHING",
    )
    .bind(tenant_id)
    .bind(bundle_id)
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if added == 1 {
        audit::record(
            tx,
            Actor::Staff(access.user_id),
            "tenant.bundle_granted",
            ("tenant", &tenant_id.to_string()),
            json!({ "bundle": key }),
            meta,
        )
        .await?;
    }
    Ok(())
}

/// Takes a bundle away from an organization. Needs `admin.tenants.manage`.
///
/// # Errors
/// `Forbidden`; `NotFound` when it doesn't have it; database errors.
pub async fn revoke_bundle(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    tenant_id: Uuid,
    bundle_id: Uuid,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::TenantsManage)?;
    let key: Option<String> = sqlx::query_scalar(
        "DELETE FROM tenant_bundles tb USING bundles b
          WHERE tb.tenant_id = $1 AND tb.bundle_id = $2 AND b.id = tb.bundle_id
         RETURNING b.key",
    )
    .bind(tenant_id)
    .bind(bundle_id)
    .fetch_optional(&mut **tx)
    .await?;
    let key = key.ok_or(AdminError::NotFound)?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "tenant.bundle_removed",
        ("tenant", &tenant_id.to_string()),
        json!({ "bundle": key }),
        meta,
    )
    .await?;
    Ok(())
}

/// Gives an organization one module on its own. Needs `admin.tenants.manage`.
///
/// # Errors
/// `Forbidden`; `NotFound` (organization or module); database errors.
pub async fn grant_module(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    tenant_id: Uuid,
    module: &str,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::TenantsManage)?;
    tenant_exists(tx, tenant_id).await?;
    let known: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM modules WHERE key = $1)")
        .bind(module)
        .fetch_one(&mut **tx)
        .await?;
    if !known {
        return Err(AdminError::NotFound);
    }
    let added = sqlx::query(
        "INSERT INTO tenant_modules (tenant_id, module_key, source, created_by)
         VALUES ($1, $2, 'staff', $3) ON CONFLICT DO NOTHING",
    )
    .bind(tenant_id)
    .bind(module)
    .bind(access.user_id)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if added == 1 {
        audit::record(
            tx,
            Actor::Staff(access.user_id),
            "tenant.module_granted",
            ("tenant", &tenant_id.to_string()),
            json!({ "module": module }),
            meta,
        )
        .await?;
    }
    Ok(())
}

/// Takes a single module away. Modules that come with a bundle stay until
/// the bundle is removed. Needs `admin.tenants.manage`.
///
/// # Errors
/// `Forbidden`; `NotFound` when it doesn't have it on its own; database errors.
pub async fn revoke_module(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    tenant_id: Uuid,
    module: &str,
    meta: &RequestMeta,
) -> Result<(), AdminError> {
    access.require(AdminPermission::TenantsManage)?;
    let removed =
        sqlx::query("DELETE FROM tenant_modules WHERE tenant_id = $1 AND module_key = $2")
            .bind(tenant_id)
            .bind(module)
            .execute(&mut **tx)
            .await?
            .rows_affected();
    if removed == 0 {
        return Err(AdminError::NotFound);
    }
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "tenant.module_removed",
        ("tenant", &tenant_id.to_string()),
        json!({ "module": module }),
        meta,
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::valid_key;

    #[test]
    fn bundle_keys_are_address_safe() {
        for ok in ["starter", "pro-2026", "a", "school-plan"] {
            assert!(valid_key(ok), "{ok}");
        }
        for bad in ["", "-x", "x-", "Pro", "a b", "a/b", &"x".repeat(41)] {
            assert!(!valid_key(bad), "{bad}");
        }
    }
}
