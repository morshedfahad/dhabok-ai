//! Invitations: single-use, expiring, bound to one email address.

use std::time::Duration;

use identity::session::CurrentUser;
use identity::{email, token};
use serde::Serialize;
use serde_json::json;
use sqlx::{PgPool, Row as _};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::access::Permission;
use crate::audit::{self, Event};
use crate::context::{self, RequestMeta};
use crate::error::TenancyError;
use crate::tenants::{TenantView, require_member};
use crate::workspaces;

/// How long an invitation stays valid.
pub const INVITATION_TTL: Duration = Duration::from_secs(7 * 24 * 3600);

#[derive(Debug, Clone, Serialize, utoipa::ToSchema)]
pub struct InvitationView {
    pub id: Uuid,
    pub email: String,
    pub role: String,
    pub workspace_id: Option<Uuid>,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
}

/// What to send.
pub struct NewInvitation<'a> {
    pub email: &'a str,
    pub role: &'a str,
    /// `None` invites tenant-wide.
    pub workspace_id: Option<Uuid>,
}

fn normalize_email(raw: &str) -> Option<String> {
    let e = raw.trim();
    let (local, domain) = e.split_once('@')?;
    (e.len() <= 254
        && !local.is_empty()
        && domain.contains('.')
        && e.matches('@').count() == 1
        && !e.chars().any(|c| c.is_whitespace() || c.is_control()))
    .then(|| e.to_owned())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Invites someone. Tenant-wide invitations need `member.invite` and
/// `member.role.assign` tenant-wide; workspace invitations need
/// `member.invite` in that workspace and a workspace-level role. Only owners
/// can invite owners.
///
/// # Errors
/// `NotFound`, `Forbidden`, validation errors, `Conflict("already_member")`.
pub async fn create(
    pool: &PgPool,
    actor: &CurrentUser,
    tenant_id: Uuid,
    invite: NewInvitation<'_>,
    app_base_url: &str,
    meta: &RequestMeta,
) -> Result<InvitationView, TenancyError> {
    let to = normalize_email(invite.email).ok_or(TenancyError::field("email", "invalid"))?;
    let mut tx = context::scoped(pool, actor.id, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor.id).await?;

    let role: Option<(String, String)> = sqlx::query_as(
        "SELECT kind, scope_level FROM roles WHERE key = $1 AND kind IN ('tenant', 'bundle')",
    )
    .bind(invite.role)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((_, scope_level)) = role else {
        return Err(TenancyError::field("role", "invalid"));
    };
    match invite.workspace_id {
        Some(ws) => {
            if !access.can_in(Permission::WorkspaceRead, ws)
                || !workspaces::exists(&mut tx, tenant_id, ws).await?
            {
                return Err(TenancyError::NotFound);
            }
            if !access.can_in(Permission::MemberInvite, ws) {
                return Err(TenancyError::Forbidden);
            }
            if scope_level != "workspace" {
                return Err(TenancyError::field("role", "not_allowed_for_workspace"));
            }
        }
        None => {
            if !access.can_tenant_wide(Permission::MemberInvite)
                || !access.can_tenant_wide(Permission::MemberRoleAssign)
            {
                return Err(TenancyError::Forbidden);
            }
            if invite.role == "tenant_owner" && !access.is_owner() {
                return Err(TenancyError::Forbidden);
            }
        }
    }

    let already: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM memberships m JOIN users u ON u.id = m.user_id
                         WHERE m.tenant_id = $1 AND u.email = $2::citext AND m.status = 'active')",
    )
    .bind(tenant_id)
    .bind(&to)
    .fetch_one(&mut *tx)
    .await?;
    if already {
        return Err(TenancyError::Conflict("already_member"));
    }

    // A new invitation replaces any pending one for the same address.
    sqlx::query(
        "UPDATE invitations SET revoked_at = now()
          WHERE tenant_id = $1 AND email = $2::citext AND accepted_at IS NULL AND revoked_at IS NULL",
    )
    .bind(tenant_id)
    .bind(&to)
    .execute(&mut *tx)
    .await?;

    let secret = token::generate();
    let id = Uuid::now_v7();
    let expires_at: OffsetDateTime = sqlx::query_scalar(
        "INSERT INTO invitations (id, tenant_id, workspace_id, email, role_key, token_hash, invited_by, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, now() + make_interval(secs => $8))
         RETURNING expires_at",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(invite.workspace_id)
    .bind(&to)
    .bind(invite.role)
    .bind(&secret.hash)
    .bind(actor.id)
    .bind(INVITATION_TTL.as_secs_f64())
    .fetch_one(&mut *tx)
    .await?;

    let tenant: (String, String) =
        sqlx::query_as("SELECT name, default_locale FROM tenants WHERE id = $1")
            .bind(tenant_id)
            .fetch_one(&mut *tx)
            .await?;
    email::enqueue_system(
        &mut tx,
        None,
        email::templates::INVITATION,
        &tenant.1,
        &to,
        json!({
            "inviter_name": actor.display_name,
            "tenant_name": tenant.0,
            "link": format!("{}/invitations/accept?token={}", app_base_url.trim_end_matches('/'), secret.plain),
            "expires_days": (INVITATION_TTL.as_secs() / 86_400).to_string(),
        }),
    )
    .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id: invite.workspace_id,
            actor_user_id: Some(actor.id),
            action: "invitation.created",
            target_type: "invitation",
            target_id: Some(id.to_string()),
            metadata: json!({ "email": to, "role": invite.role }),
        },
        meta,
    )
    .await?;
    tx.commit().await?;
    Ok(InvitationView {
        id,
        email: to,
        role: invite.role.to_owned(),
        workspace_id: invite.workspace_id,
        expires_at,
    })
}

/// Pending invitations (needs `member.invite` tenant-wide).
///
/// # Errors
/// `NotFound`, `Forbidden`.
pub async fn list_pending(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
) -> Result<Vec<InvitationView>, TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    if !access.can_tenant_wide(Permission::MemberInvite) {
        return Err(TenancyError::Forbidden);
    }
    let rows = sqlx::query(
        "SELECT id, email::text AS email, role_key, workspace_id, expires_at FROM invitations
          WHERE tenant_id = $1 AND accepted_at IS NULL AND revoked_at IS NULL AND expires_at > now()
          ORDER BY created_at DESC",
    )
    .bind(tenant_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    rows.into_iter()
        .map(|r| {
            Ok(InvitationView {
                id: r.try_get("id")?,
                email: r.try_get("email")?,
                role: r.try_get("role_key")?,
                workspace_id: r.try_get("workspace_id")?,
                expires_at: r.try_get("expires_at")?,
            })
        })
        .collect()
}

/// Revokes a pending invitation (needs `member.invite` at its scope).
///
/// # Errors
/// `NotFound`, `Forbidden`.
pub async fn revoke(
    pool: &PgPool,
    actor: Uuid,
    tenant_id: Uuid,
    invitation_id: Uuid,
    meta: &RequestMeta,
) -> Result<(), TenancyError> {
    let mut tx = context::scoped(pool, actor, Some(tenant_id)).await?;
    let access = require_member(&mut tx, tenant_id, actor).await?;
    let scope: Option<Option<Uuid>> = sqlx::query_scalar(
        "SELECT workspace_id FROM invitations
          WHERE tenant_id = $1 AND id = $2 AND accepted_at IS NULL AND revoked_at IS NULL",
    )
    .bind(tenant_id)
    .bind(invitation_id)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(workspace_id) = scope else {
        return Err(TenancyError::NotFound);
    };
    if !access.can(Permission::MemberInvite, workspace_id) {
        return Err(TenancyError::Forbidden);
    }
    sqlx::query("UPDATE invitations SET revoked_at = now() WHERE tenant_id = $1 AND id = $2")
        .bind(tenant_id)
        .bind(invitation_id)
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id,
            actor_user_id: Some(actor),
            action: "invitation.revoked",
            target_type: "invitation",
            target_id: Some(invitation_id.to_string()),
            metadata: json!({}),
        },
        meta,
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Accepts an invitation as the signed-in user. The user's verified email
/// must match the invitation. Any mismatch, expiry, reuse or revocation gets
/// the same `InvalidInvitation` answer.
///
/// # Errors
/// `InvalidInvitation`; database errors.
pub async fn accept(
    pool: &PgPool,
    user: &CurrentUser,
    plain_token: &str,
    meta: &RequestMeta,
) -> Result<TenantView, TenancyError> {
    if !token::looks_valid(plain_token) || !user.email_verified {
        return Err(TenancyError::InvalidInvitation);
    }
    let hash = token::hash(plain_token);
    let mut tx = context::scoped(pool, user.id, None).await?;
    // Row-level security lets this one invitation be read before the tenant is known.
    sqlx::query("SELECT set_config('app.invitation_token_hash', $1, true)")
        .bind(hex(&hash))
        .execute(&mut *tx)
        .await?;
    let row = sqlx::query(
        "SELECT id, tenant_id, workspace_id, role_key FROM invitations
          WHERE token_hash = $1 AND email = $2::citext
            AND accepted_at IS NULL AND revoked_at IS NULL AND expires_at > now()
          FOR UPDATE",
    )
    .bind(&hash)
    .bind(&user.email)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(TenancyError::InvalidInvitation)?;
    let invitation_id: Uuid = row.try_get("id")?;
    let tenant_id: Uuid = row.try_get("tenant_id")?;
    let workspace_id: Option<Uuid> = row.try_get("workspace_id")?;
    let role: String = row.try_get("role_key")?;
    context::set_tenant(&mut tx, tenant_id).await?;

    let existing: Option<(Uuid, String)> =
        sqlx::query_as("SELECT id, status FROM memberships WHERE tenant_id = $1 AND user_id = $2")
            .bind(tenant_id)
            .bind(user.id)
            .fetch_optional(&mut *tx)
            .await?;
    let membership_id = match existing {
        // A suspended member can't rejoin through an invitation.
        Some((_, status)) if status != "active" => return Err(TenancyError::InvalidInvitation),
        Some((id, _)) => id,
        None => {
            let id = Uuid::now_v7();
            sqlx::query("INSERT INTO memberships (id, tenant_id, user_id) VALUES ($1, $2, $3)")
                .bind(id)
                .bind(tenant_id)
                .bind(user.id)
                .execute(&mut *tx)
                .await?;
            id
        }
    };
    sqlx::query(
        "INSERT INTO role_bindings (id, tenant_id, workspace_id, membership_id, role_key)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (membership_id, role_key, coalesce(workspace_id, '00000000-0000-0000-0000-000000000000'))
         DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(tenant_id)
    .bind(workspace_id)
    .bind(membership_id)
    .bind(&role)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE invitations SET accepted_at = now(), accepted_by = $2 WHERE id = $1")
        .bind(invitation_id)
        .bind(user.id)
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut tx,
        Event {
            tenant_id,
            workspace_id,
            actor_user_id: Some(user.id),
            action: "member.joined",
            target_type: "membership",
            target_id: Some(membership_id.to_string()),
            metadata: json!({ "invitation_id": invitation_id, "role": role }),
        },
        meta,
    )
    .await?;
    tx.commit().await?;
    crate::tenants::get(pool, user.id, tenant_id).await
}
