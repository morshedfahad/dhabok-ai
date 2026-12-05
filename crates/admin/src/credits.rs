//! Credits, as platform staff manage them (roadmap step 5, part A): the
//! price of AI use in credits, the credits new organizations start with, and
//! adding or removing an organization's credits. Every change is audited.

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

const SETTING: &str = "credits";

/// The credit settings. Numbers are decimal strings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CreditSettings {
    /// Credits charged per US dollar the AI provider charges (0: AI use is
    /// free). Example: 1000 means a reply costing $0.002 uses 2 credits.
    pub credits_per_usd: String,
    /// Credits a new organization starts with.
    pub starting_credits: String,
}

/// One change to an organization's credits.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct AdminCreditEntry {
    #[schema(value_type = String, format = Uuid)]
    pub id: Uuid,
    /// `starting`, `grant`, `adjustment` or `usage`.
    pub kind: String,
    pub amount: String,
    pub balance_after: String,
    pub reason: Option<String>,
    /// Usage: the member; staff entries: the staff member.
    pub by_email: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    #[schema(value_type = String, format = DateTime)]
    pub created_at: OffsetDateTime,
}

/// An organization's credits.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct TenantCredits {
    #[schema(value_type = String, format = Uuid)]
    pub tenant_id: Uuid,
    pub tenant_name: String,
    pub balance: String,
    pub used_last_30_days: String,
    pub entries: Vec<AdminCreditEntry>,
    /// All entries, for paging.
    pub total: i64,
}

fn invalid(field: &'static str) -> AdminError {
    AdminError::Validation {
        field,
        code: "invalid",
    }
}

/// A plain decimal: optional minus sign, up to 9 digits, up to 4 decimals.
fn check_amount(field: &'static str, v: &str, allow_negative: bool) -> Result<String, AdminError> {
    let v = v.trim();
    let digits = if allow_negative {
        v.strip_prefix('-').unwrap_or(v)
    } else {
        v
    };
    let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
    let ok = !int.is_empty()
        && int.len() <= 9
        && frac.len() <= 4
        && int.bytes().all(|b| b.is_ascii_digit())
        && frac.bytes().all(|b| b.is_ascii_digit());
    if !ok {
        return Err(invalid(field));
    }
    Ok(v.to_owned())
}

async fn read_settings(conn: &mut PgConnection) -> Result<CreditSettings, AdminError> {
    let row: Option<(Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT value->>'credits_per_usd', value->>'starting_credits'
           FROM platform_settings WHERE key = $1",
    )
    .bind(SETTING)
    .fetch_optional(conn)
    .await?;
    let (rate, start) = row.unwrap_or_default();
    Ok(CreditSettings {
        credits_per_usd: rate.unwrap_or_else(|| "0".to_owned()),
        starting_credits: start.unwrap_or_else(|| "0".to_owned()),
    })
}

/// The credit settings. Needs `admin.billing.read`.
///
/// # Errors
/// `Forbidden`; database errors.
pub async fn settings(
    conn: &mut PgConnection,
    access: &PlatformAccess,
) -> Result<CreditSettings, AdminError> {
    access.require(AdminPermission::BillingRead)?;
    read_settings(conn).await
}

/// Changes the credit settings. Needs `admin.billing.manage`.
///
/// # Errors
/// `Forbidden`; `Validation`; database errors.
pub async fn update_settings(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    input: &CreditSettings,
    meta: &RequestMeta,
) -> Result<CreditSettings, AdminError> {
    access.require(AdminPermission::BillingManage)?;
    let new = CreditSettings {
        credits_per_usd: check_amount("credits_per_usd", &input.credits_per_usd, false)?,
        starting_credits: check_amount("starting_credits", &input.starting_credits, false)?,
    };
    let before = read_settings(tx).await?;
    // Stored as given, normalized by the database (e.g. "1000.50" → "1000.5").
    let saved: (String, String) = sqlx::query_as(
        "INSERT INTO platform_settings (key, value, updated_at, updated_by)
         VALUES ($1, jsonb_build_object('credits_per_usd', trim_scale($2::numeric)::text,
                                        'starting_credits', trim_scale($3::numeric)::text), now(), $4)
         ON CONFLICT (key) DO UPDATE
            SET value = EXCLUDED.value, updated_at = now(), updated_by = EXCLUDED.updated_by
         RETURNING value->>'credits_per_usd', value->>'starting_credits'",
    )
    .bind(SETTING)
    .bind(&new.credits_per_usd)
    .bind(&new.starting_credits)
    .bind(access.user_id)
    .fetch_one(&mut **tx)
    .await?;
    let saved = CreditSettings {
        credits_per_usd: saved.0,
        starting_credits: saved.1,
    };
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "settings.credits.updated",
        ("settings", SETTING),
        json!({ "from": before, "to": saved }),
        meta,
    )
    .await?;
    Ok(saved)
}

/// An organization's balance and history, newest first. Needs
/// `admin.billing.read`.
///
/// # Errors
/// `Forbidden`; `NotFound`; database errors.
pub async fn tenant_credits(
    conn: &mut PgConnection,
    access: &PlatformAccess,
    tenant_id: Uuid,
    (limit, offset): (i64, i64),
) -> Result<TenantCredits, AdminError> {
    access.require(AdminPermission::BillingRead)?;
    let head: Option<(String, String, String, i64)> = sqlx::query_as(
        "SELECT t.name,
                COALESCE((SELECT balance FROM credit_accounts WHERE tenant_id = t.id), 0)::text,
                COALESCE((SELECT -sum(amount) FROM credit_entries
                           WHERE tenant_id = t.id AND kind = 'usage'
                             AND created_at > now() - interval '30 days'), 0)::text,
                (SELECT count(*) FROM credit_entries WHERE tenant_id = t.id)
           FROM tenants t WHERE t.id = $1",
    )
    .bind(tenant_id)
    .fetch_optional(&mut *conn)
    .await?;
    let (tenant_name, balance, used, total) = head.ok_or(AdminError::NotFound)?;
    let rows = sqlx::query(
        "SELECT e.id, e.kind, e.amount::text AS amount, e.balance_after::text AS balance_after,
                e.reason, u.email AS by_email, e.created_at
           FROM credit_entries e
           LEFT JOIN users u ON u.id = COALESCE(e.created_by, e.user_id)
          WHERE e.tenant_id = $1
          ORDER BY e.created_at DESC, e.id DESC LIMIT $2 OFFSET $3",
    )
    .bind(tenant_id)
    .bind(limit)
    .bind(offset)
    .fetch_all(&mut *conn)
    .await?;
    let items = rows
        .iter()
        .map(|r| {
            Ok(AdminCreditEntry {
                id: r.try_get("id")?,
                kind: r.try_get("kind")?,
                amount: r.try_get("amount")?,
                balance_after: r.try_get("balance_after")?,
                reason: r.try_get("reason")?,
                by_email: r.try_get("by_email")?,
                created_at: r.try_get("created_at")?,
            })
        })
        .collect::<Result<_, sqlx::Error>>()?;
    Ok(TenantCredits {
        tenant_id,
        tenant_name,
        balance,
        used_last_30_days: used,
        entries: items,
        total,
    })
}

/// Adds (positive) or removes (negative) credits, with a reason. Needs
/// `admin.billing.manage`. Returns the new balance.
///
/// # Errors
/// `Forbidden`; `Validation` on `amount` / `reason`; `NotFound`; database
/// errors.
pub async fn adjust(
    tx: &mut Transaction<'_, Postgres>,
    access: &PlatformAccess,
    tenant_id: Uuid,
    amount: &str,
    reason: &str,
    meta: &RequestMeta,
) -> Result<String, AdminError> {
    access.require(AdminPermission::BillingManage)?;
    let amount = check_amount("amount", amount, true)?;
    let reason = reason.trim();
    if reason.is_empty() {
        return Err(AdminError::Validation {
            field: "reason",
            code: "required",
        });
    }
    if reason.chars().count() > 200 || reason.chars().any(char::is_control) {
        return Err(invalid("reason"));
    }
    let exists: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tenants WHERE id = $1)")
        .bind(tenant_id)
        .fetch_one(&mut **tx)
        .await?;
    if !exists {
        return Err(AdminError::NotFound);
    }
    let id = Uuid::now_v7();
    let row: Option<(String, String)> = sqlx::query_as(
        "INSERT INTO credit_entries (id, tenant_id, kind, amount, reason, created_by)
         SELECT $1, $2, CASE WHEN a > 0 THEN 'grant' ELSE 'adjustment' END, a, $4, $5
           FROM (SELECT $3::numeric AS a) x WHERE a <> 0
         RETURNING amount::text, balance_after::text",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(&amount)
    .bind(reason)
    .bind(access.user_id)
    .fetch_optional(&mut **tx)
    .await?;
    let (amount, balance) = row.ok_or_else(|| invalid("amount"))?;
    audit::record(
        tx,
        Actor::Staff(access.user_id),
        "tenant.credits.adjusted",
        ("tenant", &tenant_id.to_string()),
        json!({ "entry_id": id, "amount": amount, "balance_after": balance, "reason": reason }),
        meta,
    )
    .await?;
    Ok(balance)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_are_plain_decimals() {
        assert!(check_amount("a", "100", false).is_ok());
        assert!(check_amount("a", " 0.5 ", false).is_ok_and(|v| v == "0.5"));
        assert!(check_amount("a", "-25.25", true).is_ok());
        assert!(check_amount("a", "-1", false).is_err());
        assert!(check_amount("a", "1e5", true).is_err());
        assert!(check_amount("a", "1.23456", true).is_err());
        assert!(check_amount("a", "1234567890", true).is_err());
        assert!(check_amount("a", "", true).is_err());
        assert!(check_amount("a", ".5", true).is_err());
    }
}
