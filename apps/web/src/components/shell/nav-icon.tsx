import { Activity, Building2, House, UserRound } from "lucide-react";

import type { NavIcon as NavIconName } from "@/lib/navigation";

const icons = { home: House, orgs: Building2, account: UserRound, status: Activity } as const;

/** Decorative icon for a navigation item; the visible or sr-only label names it. */
export function NavIcon({ name, className }: { name: NavIconName; className?: string }) {
  const Icon = icons[name];
  return <Icon aria-hidden="true" focusable="false" className={className} />;
}
