/**
 * Platform permission keys the admin app shows sections and buttons for. The
 * API checks every one again; hiding a button is only a convenience.
 */
export const P = {
  access: "admin.access",
  usersRead: "admin.users.read",
  usersManage: "admin.users.manage",
  tenantsRead: "admin.tenants.read",
  tenantsManage: "admin.tenants.manage",
  rolesRead: "admin.roles.read",
  auditRead: "admin.audit.read",
  settingsRead: "admin.settings.read",
  settingsManage: "admin.settings.manage",
  modulesRead: "admin.modules.read",
  modulesManage: "admin.modules.manage",
  aiRead: "admin.ai.read",
  aiManage: "admin.ai.manage",
  billingRead: "admin.billing.read",
  billingManage: "admin.billing.manage",
  monitoringRead: "admin.monitoring.read",
  monitoringManage: "admin.monitoring.manage",
} as const;

export type Permission = (typeof P)[keyof typeof P];

export function can(staff: { permissions: readonly string[] }, permission: Permission): boolean {
  return staff.permissions.includes(permission);
}

export type NavIconName =
  | "overview"
  | "users"
  | "organizations"
  | "roles"
  | "modules"
  | "bundles"
  | "ai"
  | "agentTemplates"
  | "knowledge"
  | "workflows"
  | "workflowTemplates"
  | "tools"
  | "capabilities"
  | "departmentTemplates"
  | "workforce"
  | "credits"
  | "payments"
  | "monitoring"
  | "settings"
  | "languages"
  | "branding"
  | "emails"
  | "help"
  | "support"
  | "audit";

export interface NavItem {
  id: NavIconName;
  href: string;
  permission: Permission;
}

/** The admin sections, in menu order. */
export const adminNav: readonly NavItem[] = [
  { id: "overview", href: "/", permission: P.access },
  { id: "users", href: "/users", permission: P.usersRead },
  { id: "organizations", href: "/organizations", permission: P.tenantsRead },
  { id: "support", href: "/support", permission: P.usersRead },
  { id: "roles", href: "/roles", permission: P.rolesRead },
  { id: "modules", href: "/modules", permission: P.modulesRead },
  { id: "bundles", href: "/bundles", permission: P.modulesRead },
  { id: "ai", href: "/ai", permission: P.aiRead },
  { id: "agentTemplates", href: "/agent-templates", permission: P.aiRead },
  { id: "workflowTemplates", href: "/workflow-templates", permission: P.aiRead },
  { id: "tools", href: "/tools", permission: P.aiRead },
  { id: "capabilities", href: "/capabilities", permission: P.aiRead },
  { id: "departmentTemplates", href: "/department-templates", permission: P.aiRead },
  { id: "workforce", href: "/workforce", permission: P.settingsRead },
  { id: "knowledge", href: "/knowledge", permission: P.settingsRead },
  { id: "workflows", href: "/workflows", permission: P.settingsRead },
  { id: "credits", href: "/credits", permission: P.billingRead },
  { id: "payments", href: "/payments", permission: P.billingRead },
  { id: "monitoring", href: "/monitoring", permission: P.monitoringRead },
  { id: "settings", href: "/settings", permission: P.settingsRead },
  { id: "languages", href: "/languages", permission: P.settingsRead },
  { id: "branding", href: "/branding", permission: P.settingsRead },
  { id: "emails", href: "/email-templates", permission: P.settingsRead },
  { id: "help", href: "/help", permission: P.settingsRead },
  { id: "audit", href: "/audit", permission: P.auditRead },
];

/** The sections this staff member may open. */
export function visibleNav(staff: { permissions: readonly string[] }): NavItem[] {
  return adminNav.filter((item) => can(staff, item.permission));
}

/** Whether `pathname` is inside the section `href`. */
export function isActive(href: string, pathname: string): boolean {
  return href === "/" ? pathname === "/" : pathname === href || pathname.startsWith(`${href}/`);
}
