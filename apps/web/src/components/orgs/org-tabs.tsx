"use client";

import Link from "next/link";
import { usePathname } from "next/navigation";
import { useTranslations } from "next-intl";

import { cn } from "@dhabok/ui/cn";

/** Section navigation inside one organization. */
export function OrgTabs({ tenantId }: { tenantId: string }) {
  const t = useTranslations("orgs");
  const pathname = usePathname();
  const base = `/orgs/${tenantId}`;
  const tabs = [
    {
      href: base,
      label: t("tabOverview"),
      active: pathname === base || pathname.startsWith(`${base}/workspaces`),
    },
    {
      href: `${base}/members`,
      label: t("tabMembers"),
      active: pathname.startsWith(`${base}/members`),
    },
    { href: `${base}/audit`, label: t("tabAudit"), active: pathname.startsWith(`${base}/audit`) },
  ];

  return (
    <nav
      aria-label={t("sections")}
      className="border-border -mx-4 overflow-x-auto border-b px-4 md:mx-0 md:px-0"
    >
      <ul className="flex gap-1">
        {tabs.map((tab) => (
          <li key={tab.href}>
            <Link
              href={tab.href}
              aria-current={tab.active ? "page" : undefined}
              className={cn(
                "text-text-muted hover:text-text flex h-11 items-center border-b-2 border-transparent px-3 text-sm font-medium whitespace-nowrap",
                tab.active && "border-primary text-text",
              )}
            >
              {tab.label}
            </Link>
          </li>
        ))}
      </ul>
    </nav>
  );
}
