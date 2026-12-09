"use client";

import type { IconBrand, Logos } from "@dhabok/ui/brand";
import { SiteLogo } from "@dhabok/ui/site-logo";
import { PanelLeftClose, PanelLeftOpen } from "lucide-react";
import Link from "next/link";
import { usePathname } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState, useTransition } from "react";

import type { SidebarState } from "@/i18n/config";
import { setSidebar } from "@/lib/actions";
import { cn } from "@dhabok/ui/cn";
import { isActive, primaryNav } from "@/lib/navigation";

import { NavIcon } from "./nav-icon";

/**
 * Desktop and tablet navigation.
 * - 768–1023px: always a narrow icon rail.
 * - 1024px and up: expanded or collapsed, remembered in a cookie.
 * Hidden below 768px, where the bottom bar takes over.
 */
export function Sidebar({
  initialState,
  siteName,
  logos,
  icon,
}: {
  initialState: SidebarState;
  siteName: string;
  logos: Logos;
  icon: IconBrand;
}) {
  const t = useTranslations("nav");
  const pathname = usePathname();
  const [state, setState] = useState<SidebarState>(initialState);
  const [, startTransition] = useTransition();
  const expanded = state === "expanded";

  function toggle() {
    const next: SidebarState = expanded ? "collapsed" : "expanded";
    setState(next);
    const form = new FormData();
    form.set("sidebar", next);
    startTransition(() => setSidebar(form));
  }

  return (
    <aside
      data-state={state}
      className={cn(
        "group/sidebar border-border bg-surface fixed inset-y-0 left-0 z-30 hidden flex-col border-r md:flex",
        "w-[var(--sidebar-collapsed)] transition-[width] duration-[var(--motion-base)] ease-out",
        expanded && "lg:w-[var(--sidebar-expanded)]",
      )}
    >
      <div className="border-border flex h-16 items-center gap-2 border-b px-4">
        <SiteLogo logos={logos} icon={icon} />
        <span className={cn("truncate font-semibold", "sr-only", expanded && "lg:not-sr-only")}>
          {siteName}
        </span>
      </div>

      <nav aria-label={t("label")} id="primary-nav" className="flex-1 overflow-y-auto p-2">
        <ul className="flex flex-col gap-1">
          {primaryNav.map((item) => {
            const active = isActive(item, pathname);
            return (
              <li key={item.id}>
                <Link
                  href={item.href}
                  aria-current={active ? "page" : undefined}
                  title={t(item.labelKey)}
                  className={cn(
                    "rounded-ui text-text-muted hover:bg-surface-muted hover:text-text flex h-11 items-center gap-3 px-3 text-sm font-medium transition-colors duration-[var(--motion-fast)]",
                    active && "bg-surface-muted text-text",
                  )}
                >
                  <NavIcon name={item.icon} className="size-5 shrink-0" />
                  <span className={cn("truncate", "sr-only", expanded && "lg:not-sr-only")}>
                    {t(item.labelKey)}
                  </span>
                </Link>
              </li>
            );
          })}
        </ul>
      </nav>

      <div className="border-border hidden border-t p-2 lg:block">
        <button
          type="button"
          onClick={toggle}
          aria-expanded={expanded}
          aria-controls="primary-nav"
          className="rounded-ui text-text-muted hover:bg-surface-muted hover:text-text flex h-11 w-full items-center gap-3 px-3 text-sm"
        >
          {expanded ? (
            <PanelLeftClose aria-hidden="true" className="size-5 shrink-0" />
          ) : (
            <PanelLeftOpen aria-hidden="true" className="size-5 shrink-0" />
          )}
          <span className={cn("truncate", !expanded && "sr-only")}>
            {expanded ? t("collapse") : t("expand")}
          </span>
        </button>
      </div>
    </aside>
  );
}
