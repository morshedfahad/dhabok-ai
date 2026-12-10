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
  | "markets"
  | "support"
  | "audit";

export type NavGroup = "start" | "people" | "features" | "ai" | "money" | "site" | "activity";

export interface NavItem {
  id: NavIconName;
  href: string;
  permission: Permission;
  group: NavGroup;
}

/** The admin sections, in menu order. */
export const adminNav: readonly NavItem[] = [
  { id: "overview", href: "/", permission: P.access, group: "start" },
  { id: "users", href: "/users", permission: P.usersRead, group: "people" },
  { id: "organizations", href: "/organizations", permission: P.tenantsRead, group: "people" },
  { id: "support", href: "/support", permission: P.usersRead, group: "people" },
  { id: "roles", href: "/roles", permission: P.rolesRead, group: "people" },
  { id: "modules", href: "/modules", permission: P.modulesRead, group: "features" },
  { id: "bundles", href: "/bundles", permission: P.modulesRead, group: "features" },
  { id: "markets", href: "/markets", permission: P.modulesRead, group: "features" },
  { id: "ai", href: "/ai", permission: P.aiRead, group: "ai" },
  { id: "agentTemplates", href: "/agent-templates", permission: P.aiRead, group: "ai" },
  { id: "workflowTemplates", href: "/workflow-templates", permission: P.aiRead, group: "ai" },
  { id: "tools", href: "/tools", permission: P.aiRead, group: "ai" },
  { id: "capabilities", href: "/capabilities", permission: P.aiRead, group: "ai" },
  { id: "departmentTemplates", href: "/department-templates", permission: P.aiRead, group: "ai" },
  { id: "workforce", href: "/workforce", permission: P.settingsRead, group: "ai" },
  { id: "knowledge", href: "/knowledge", permission: P.settingsRead, group: "ai" },
  { id: "workflows", href: "/workflows", permission: P.settingsRead, group: "ai" },
  { id: "credits", href: "/credits", permission: P.billingRead, group: "money" },
  { id: "payments", href: "/payments", permission: P.billingRead, group: "money" },
  { id: "settings", href: "/settings", permission: P.settingsRead, group: "site" },
  { id: "languages", href: "/languages", permission: P.settingsRead, group: "site" },
  { id: "branding", href: "/branding", permission: P.settingsRead, group: "site" },
  { id: "emails", href: "/email-templates", permission: P.settingsRead, group: "site" },
  { id: "help", href: "/help", permission: P.settingsRead, group: "site" },
  { id: "monitoring", href: "/monitoring", permission: P.monitoringRead, group: "activity" },
  { id: "audit", href: "/audit", permission: P.auditRead, group: "activity" },
];

/** The sections this staff member may open. */
export function visibleNav(staff: { permissions: readonly string[] }): NavItem[] {
  return adminNav.filter((item) => can(staff, item.permission));
}

/** Whether `pathname` is inside the section `href`. */
export function isActive(href: string, pathname: string): boolean {
  return href === "/" ? pathname === "/" : pathname === href || pathname.startsWith(`${href}/`);
}
