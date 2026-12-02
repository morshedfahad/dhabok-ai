/**
 * Navigation metadata. Lists only destinations that exist; a test fails if
 * any entry points at a missing page. From Phase 3 this list is built on the
 * server from module entitlements and permissions.
 */
export type NavIcon = "home" | "orgs" | "account" | "status";

export interface NavItem {
  id: string;
  href: string;
  /** Key under `nav` in the message catalogues. */
  labelKey: "home" | "orgs" | "account" | "status";
  icon: NavIcon;
}

export const primaryNav: readonly NavItem[] = [
  { id: "home", href: "/", labelKey: "home", icon: "home" },
  { id: "orgs", href: "/orgs", labelKey: "orgs", icon: "orgs" },
  { id: "account", href: "/account", labelKey: "account", icon: "account" },
  { id: "status", href: "/status", labelKey: "status", icon: "status" },
];

/** True when `pathname` is the item's page or one of its sub-pages. */
export function isActive(item: NavItem, pathname: string): boolean {
  if (item.href === "/") return pathname === "/";
  return pathname === item.href || pathname.startsWith(`${item.href}/`);
}
