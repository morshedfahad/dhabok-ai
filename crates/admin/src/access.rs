//! Platform staff permissions from `platform_role_bindings`.

use std::collections::BTreeSet;

use sqlx::{PgConnection, Row as _};
use uuid::Uuid;

use crate::error::AdminError;

/// Platform permissions. Keys match the `permissions` table (scope `platform`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AdminPermission {
    Access,
    UsersRead,
    UsersManage,
    TenantsRead,
    TenantsManage,
    RolesRead,
    RolesManage,
    SettingsRead,
    SettingsManage,
    ModulesRead,
    ModulesManage,
    AiRead,
    AiManage,
    BillingRead,
    BillingManage,
    AuditRead,
    MonitoringRead,
    MonitoringManage,
}

impl AdminPermission {
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::Access => "admin.access",
            Self::UsersRead => "admin.users.read",
            Self::UsersManage => "admin.users.manage",
            Self::TenantsRead => "admin.tenants.read",
            Self::TenantsManage => "admin.tenants.manage",
            Self::RolesRead => "admin.roles.read",
            Self::RolesManage => "admin.roles.manage",
            Self::SettingsRead => "admin.settings.read",
            Self::SettingsManage => "admin.settings.manage",
            Self::ModulesRead => "admin.modules.read",
            Self::ModulesManage => "admin.modules.manage",
            Self::AiRead => "admin.ai.read",
            Self::AiManage => "admin.ai.manage",
            Self::BillingRead => "admin.billing.read",
            Self::BillingManage => "admin.billing.manage",
            Self::AuditRead => "admin.audit.read",
            Self::MonitoringRead => "admin.monitoring.read",
            Self::MonitoringManage => "admin.monitoring.manage",
        }
    }
}

/// What one staff member may do on the platform.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlatformAccess {
    pub user_id: Uuid,
    /// Platform role keys, sorted.
    pub roles: BTreeSet<String>,
    /// Permission keys from those roles, sorted.
    pub permissions: BTreeSet<String>,
}

impl PlatformAccess {
    /// Loads the user's platform roles and permissions. `None` when the user
    /// holds no platform role or isn't an active account.
    ///
    /// # Errors
    /// Returns a database error.
    pub async fn load(conn: &mut PgConnection, user_id: Uuid) -> Result<Option<Self>, AdminError> {
        let rows = sqlx::query(
            "SELECT b.role_key, rp.permission_key
               FROM platform_role_bindings b
               JOIN roles r ON r.key = b.role_key AND r.kind = 'platform'
               JOIN users u ON u.id = b.user_id AND u.status = 'active'
               LEFT JOIN role_permissions rp ON rp.role_key = b.role_key
               LEFT JOIN permissions p ON p.key = rp.permission_key AND p.scope = 'platform'
              WHERE b.user_id = $1",
        )
        .bind(user_id)
        .fetch_all(conn)
        .await?;
        if rows.is_empty() {
            return Ok(None);
        }
        let mut access = Self {
            user_id,
            ..Self::default()
        };
        for row in rows {
            access.roles.insert(row.try_get("role_key")?);
            if let Some(p) = row.try_get::<Option<String>, _>("permission_key")? {
                access.permissions.insert(p);
            }
        }
        Ok(Some(access))
    }

    #[must_use]
    pub fn has(&self, permission: AdminPermission) -> bool {
        self.permissions.contains(permission.key())
    }

    /// # Errors
    /// `Forbidden` without the permission.
    pub fn require(&self, permission: AdminPermission) -> Result<(), AdminError> {
        if self.has(permission) {
            Ok(())
        } else {
            Err(AdminError::Forbidden)
        }
    }
}
