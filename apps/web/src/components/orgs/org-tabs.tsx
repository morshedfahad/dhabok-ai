"use client";

import Link from "next/link";
import { usePathname } from "next/navigation";
import { useTranslations } from "next-intl";

import { cn } from "@dhabok/ui/cn";

import { orgTabs } from "@/lib/org-tabs";

/**
 * Section navigation inside one organization. The entries come from the API
 * (`/tenants/{id}/navigation`), built from the caller's permissions and the
 * organization's modules.
 */
export function OrgTabs({ tenantId, entries }: { tenantId: string; entries: string[] }) {
  const t = useTranslations("orgs");
  const pathname = usePathname();

  return (
    <nav
      aria-label={t("sections")}
      className="border-border -mx-4 [scrollbar-width:none] overflow-x-auto border-b px-4 md:mx-0 md:px-0 lg:hidden"
    >
      <ul className="flex gap-1">
        {orgTabs(tenantId, entries).map((tab) => {
          const active = tab.match(pathname);
          return (
            <li key={tab.href}>
              <Link
                href={tab.href}
                aria-current={active ? "page" : undefined}
                className={cn(
                  "text-text-muted hover:text-text flex h-11 items-center border-b-2 border-transparent px-3 text-sm font-medium whitespace-nowrap transition-colors duration-[var(--motion-fast)]",
                  active && "border-primary text-text",
                )}
              >
                {t(tab.label)}
              </Link>
            </li>
          );
        })}
      </ul>
    </nav>
  );
}
