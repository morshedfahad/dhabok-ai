"use client";

import { cn } from "@dhabok/ui/cn";
import {
  CircleHelp,
  Inbox,
  Activity,
  BookOpen,
  Layers,
  Wrench,
  Puzzle,
  Network,
  Users,
  Workflow,
  Building2,
  Languages,
  Blocks,
  Bot,
  BrainCircuit,
  Coins,
  CreditCard,
  LineChart,
  LayoutDashboard,
  Package,
  Palette,
  Mail,
  ScrollText,
  Settings,
  ShieldCheck,
  UsersRound,
} from "lucide-react";
import Link from "next/link";
import { usePathname } from "next/navigation";

import { isActive, type NavIconName } from "@/lib/permissions";

const icons = {
  overview: LayoutDashboard,
  users: UsersRound,
  organizations: Building2,
  roles: ShieldCheck,
  modules: Blocks,
  bundles: Package,
  markets: LineChart,
  ai: BrainCircuit,
  agentTemplates: Bot,
  knowledge: BookOpen,
  workflows: Workflow,
  workflowTemplates: Layers,
  tools: Wrench,
  capabilities: Puzzle,
  departmentTemplates: Network,
  workforce: Users,
  credits: Coins,
  payments: CreditCard,
  monitoring: Activity,
  settings: Settings,
  languages: Languages,
  branding: Palette,
  emails: Mail,
  help: CircleHelp,
  support: Inbox,
  audit: ScrollText,
} as const;

export interface NavLink {
  id: NavIconName;
  href: string;
  label: string;
  /** The group's name, shown above its first link in the sidebar. */
  group?: string;
}

/** Consecutive links with the same group, in order. */
export function groupLinks(items: NavLink[]): { group: string; items: NavLink[] }[] {
  const out: { group: string; items: NavLink[] }[] = [];
  for (const item of items) {
    const g = item.group ?? "";
    const last = out[out.length - 1];
    if (last && last.group === g) last.items.push(item);
    else out.push({ group: g, items: [item] });
  }
  return out;
}

/**
 * The admin sections. `sidebar` is the column on screens 768px and wider;
 * `bar` is a row that scrolls sideways under the header on phones.
 */
export function AdminNav({
  items,
  label,
  variant,
}: {
  items: NavLink[];
  label: string;
  variant: "sidebar" | "bar";
}) {
  const pathname = usePathname();
  const link = (item: NavLink) => {
    const Icon = icons[item.id];
    const active = isActive(item.href, pathname);
    return (
      <li key={item.id}>
        <Link
          href={item.href}
          // Every section is a live, per-request page: preloading all of
          // them on each render and refresh only adds server work (and
          // can trip the edge's per-address rate limit).
          prefetch={false}
          aria-current={active ? "page" : undefined}
          className={cn(
            "rounded-ui text-text-muted hover:bg-surface-muted hover:text-text flex h-11 items-center gap-3 px-3 text-sm font-medium whitespace-nowrap transition-colors duration-[var(--motion-fast)]",
            active && "bg-surface-muted text-text",
          )}
        >
          <Icon aria-hidden="true" className="size-5 shrink-0" />
          {item.label}
        </Link>
      </li>
    );
  };
  if (variant === "bar") {
    return (
      <nav aria-label={label} className="overflow-x-auto">
        <ul className="flex w-max gap-1 px-2 py-2">{items.map(link)}</ul>
      </nav>
    );
  }
  return (
    <nav aria-label={label} className="flex flex-col gap-3">
      {groupLinks(items).map((g, i) => (
        <div key={`${g.group}-${i}`} className="flex flex-col gap-1">
          {g.group ? (
            <p
              id={`nav-group-${i}`}
              className="text-text-muted px-3 pt-1 text-xs font-semibold tracking-wide uppercase"
            >
              {g.group}
            </p>
          ) : null}
          <ul
            className="flex flex-col gap-1"
            aria-labelledby={g.group ? `nav-group-${i}` : undefined}
          >
            {g.items.map(link)}
          </ul>
        </div>
      ))}
    </nav>
  );
}
