//! Server-side authorization from role bindings.
//!
//! A binding grants a role tenant-wide (`workspace_id` NULL) or in one
//! workspace. Tenant-wide permissions apply to every workspace in the tenant;
//! workspace permissions apply only there.

use std::collections::{HashMap, HashSet};

use sqlx::{PgConnection, Row as _};
use uuid::Uuid;

/// Tenant permissions. Keys match the `permissions` table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Permission {
    TenantRead,
    TenantUpdate,
    WorkspaceCreate,
    WorkspaceRead,
    WorkspaceUpdate,
    MemberRead,
    MemberInvite,
    MemberRemove,
    MemberRoleAssign,
    TeamRead,
    TeamManage,
    AuditRead,
    AgentRead,
    AgentManage,
    AgentChat,
    BillingRead,
    BillingManage,
    KnowledgeRead,
    KnowledgeManage,
    WorkflowRead,
    WorkflowManage,
    WorkflowRun,
    ObjectiveRead,
    ObjectiveRun,
    ObjectiveManage,
    DepartmentRead,
    DepartmentManage,
    ArtifactRead,
    ArtifactManage,
    MemoryManage,
    ConnectionManage,
    MonitoringRead,
    AlertManage,
    SocialRead,
    SocialPost,
    SocialPublish,
    ShopRead,
    ShopOrders,
    ShopManage,
}

impl Permission {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::TenantRead => "tenant.read",
            Self::TenantUpdate => "tenant.update",
            Self::WorkspaceCreate => "workspace.create",
            Self::WorkspaceRead => "workspace.read",
            Self::WorkspaceUpdate => "workspace.update",
            Self::MemberRead => "member.read",
            Self::MemberInvite => "member.invite",
            Self::MemberRemove => "member.remove",
            Self::MemberRoleAssign => "member.role.assign",
            Self::TeamRead => "team.read",
            Self::TeamManage => "team.manage",
            Self::AuditRead => "audit.read",
            Self::AgentRead => "agent.read",
            Self::AgentManage => "agent.manage",
            Self::AgentChat => "agent.chat",
            Self::BillingRead => "billing.read",
            Self::BillingManage => "billing.manage",
            Self::KnowledgeRead => "knowledge.read",
            Self::KnowledgeManage => "knowledge.manage",
            Self::WorkflowRead => "workflow.read",
            Self::WorkflowManage => "workflow.manage",
            Self::WorkflowRun => "workflow.run",
            Self::ObjectiveRead => "objective.read",
            Self::ObjectiveRun => "objective.run",
            Self::ObjectiveManage => "objective.manage",
            Self::DepartmentRead => "department.read",
            Self::DepartmentManage => "department.manage",
            Self::ArtifactRead => "artifact.read",
            Self::ArtifactManage => "artifact.manage",
            Self::MemoryManage => "memory.manage",
            Self::ConnectionManage => "connection.manage",
            Self::MonitoringRead => "monitoring.read",
            Self::AlertManage => "alert.manage",
            Self::SocialRead => "social.read",
            Self::SocialPost => "social.post",
            Self::SocialPublish => "social.publish",
            Self::ShopRead => "shop.read",
            Self::ShopOrders => "shop.orders",
            Self::ShopManage => "shop.manage",
        }
    }
}

/// What one user may do in one tenant.
#[derive(Clone, Debug, Default)]
pub struct Access {
    pub tenant_id: Uuid,
    pub user_id: Uuid,
    pub membership_id: Uuid,
    /// Role keys bound tenant-wide.
    pub tenant_roles: HashSet<String>,
    tenant_wide: HashSet<String>,
    per_workspace: HashMap<Uuid, HashSet<String>>,
}

impl Access {
    /// Loads the caller's access, or `None` when they aren't an active member
    /// (callers turn that into `NotFound`).
    ///
    /// # Errors
    /// Returns a database error.
    pub async fn load(
        conn: &mut PgConnection,
        tenant_id: Uuid,
        user_id: Uuid,
    ) -> Result<Option<Self>, sqlx::Error> {
        let membership: Option<Uuid> = sqlx::query_scalar(
            "SELECT m.id FROM memberships m JOIN tenants t ON t.id = m.tenant_id
              WHERE m.tenant_id = $1 AND m.user_id = $2
                AND m.status = 'active' AND t.status = 'active'",
        )
        .bind(tenant_id)
        .bind(user_id)
        .fetch_optional(&mut *conn)
        .await?;
        let Some(membership_id) = membership else {
            return Ok(None);
        };
        let rows = sqlx::query(
            "SELECT b.workspace_id, b.role_key, rp.permission_key
               FROM role_bindings b
               LEFT JOIN role_permissions rp ON rp.role_key = b.role_key
              WHERE b.tenant_id = $1 AND b.membership_id = $2",
        )
        .bind(tenant_id)
        .bind(membership_id)
        .fetch_all(&mut *conn)
        .await?;

        let mut access = Self {
            tenant_id,
            user_id,
            membership_id,
            ..Self::default()
        };
        for row in rows {
            let workspace: Option<Uuid> = row.try_get("workspace_id")?;
            let role: String = row.try_get("role_key")?;
            let permission: Option<String> = row.try_get("permission_key")?;
            match workspace {
                None => {
                    access.tenant_roles.insert(role);
                    if let Some(p) = permission {
                        access.tenant_wide.insert(p);
                    }
                }
                Some(ws) => {
                    let set = access.per_workspace.entry(ws).or_default();
                    if let Some(p) = permission {
                        set.insert(p);
                    }
                }
            }
        }
        Ok(Some(access))
    }

    /// Permission across the whole tenant.
    #[must_use]
    pub fn can_tenant_wide(&self, permission: Permission) -> bool {
        self.tenant_wide.contains(permission.key())
    }

    /// Permission in one workspace (tenant-wide grants count).
    #[must_use]
    pub fn can_in(&self, permission: Permission, workspace_id: Uuid) -> bool {
        self.can_tenant_wide(permission)
            || self
                .per_workspace
                .get(&workspace_id)
                .is_some_and(|set| set.contains(permission.key()))
    }

    /// Permission at the given scope: tenant-wide when `workspace_id` is `None`.
    #[must_use]
    pub fn can(&self, permission: Permission, workspace_id: Option<Uuid>) -> bool {
        match workspace_id {
            None => self.can_tenant_wide(permission),
            Some(ws) => self.can_in(permission, ws),
        }
    }

    /// Workspaces where the permission holds. `None` means "all of them".
    #[must_use]
    pub fn workspaces_with(&self, permission: Permission) -> Option<Vec<Uuid>> {
        if self.can_tenant_wide(permission) {
            return None;
        }
        Some(
            self.per_workspace
                .iter()
                .filter(|(_, set)| set.contains(permission.key()))
                .map(|(ws, _)| *ws)
                .collect(),
        )
    }

    #[must_use]
    pub fn is_owner(&self) -> bool {
        self.tenant_roles.contains("tenant_owner")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn access(tenant: &[&str], ws: &[(Uuid, &[&str])]) -> Access {
        Access {
            tenant_wide: tenant.iter().map(|s| (*s).to_owned()).collect(),
            per_workspace: ws
                .iter()
                .map(|(id, ps)| (*id, ps.iter().map(|s| (*s).to_owned()).collect()))
                .collect(),
            ..Access::default()
        }
    }

    #[test]
    fn tenant_wide_grants_apply_everywhere() {
        let a = access(&["team.manage"], &[]);
        assert!(a.can_in(Permission::TeamManage, Uuid::now_v7()));
        assert_eq!(a.workspaces_with(Permission::TeamManage), None);
    }

    #[test]
    fn workspace_grants_stay_in_their_workspace() {
        let w1 = Uuid::now_v7();
        let w2 = Uuid::now_v7();
        let a = access(&[], &[(w1, &["workspace.read", "team.read"])]);
        assert!(a.can_in(Permission::WorkspaceRead, w1));
        assert!(!a.can_in(Permission::WorkspaceRead, w2));
        assert!(!a.can_tenant_wide(Permission::WorkspaceRead));
        assert_eq!(a.workspaces_with(Permission::TeamRead), Some(vec![w1]));
        assert_eq!(a.workspaces_with(Permission::TeamManage), Some(vec![]));
    }
}
