//! Request-scoped database context for row-level security.

use std::net::IpAddr;

use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

/// Who is asking, for audit records.
#[derive(Clone, Debug, Default)]
pub struct RequestMeta {
    pub request_id: Option<String>,
    pub ip: Option<IpAddr>,
}

/// Begins a transaction with the row-level-security context set:
/// `app.user_id` always, `app.tenant_id` when the request targets a tenant.
/// Both are transaction-local, so they can't leak to the next pooled request.
///
/// # Errors
/// Returns a database error.
pub async fn scoped(
    pool: &PgPool,
    user_id: Uuid,
    tenant_id: Option<Uuid>,
) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query(
        "SELECT set_config('app.user_id', $1, true),
                set_config('app.tenant_id', coalesce($2, ''), true)",
    )
    .bind(user_id.to_string())
    .bind(tenant_id.map(|t| t.to_string()))
    .execute(&mut *tx)
    .await?;
    Ok(tx)
}

/// Switches the transaction's tenant context (used when creating a tenant or
/// accepting an invitation, once the tenant is known).
///
/// # Errors
/// Returns a database error.
pub async fn set_tenant(
    tx: &mut Transaction<'static, Postgres>,
    tenant_id: Uuid,
) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT set_config('app.tenant_id', $1, true)")
        .bind(tenant_id.to_string())
        .execute(&mut **tx)
        .await
        .map(|_| ())
}
