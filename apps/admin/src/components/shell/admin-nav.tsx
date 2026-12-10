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
  return (
    <nav aria-label={label} className={variant === "bar" ? "overflow-x-auto" : undefined}>
      <ul className={cn("flex gap-1", variant === "sidebar" ? "flex-col" : "w-max px-2 py-2")}>
        {items.map((item) => {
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
        })}
      </ul>
    </nav>
  );
}
