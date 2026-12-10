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
import { GROUPS, inSection, orgIdOf, orgSections, sectionHref } from "@/lib/org-nav";

import { NavIcon } from "./nav-icon";
import { useCurrentOrg } from "./org-store";
import { SectionIcon } from "./section-icon";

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
  const tOrgs = useTranslations("orgs");
  const pathname = usePathname();
  const [state, setState] = useState<SidebarState>(initialState);
  const [, startTransition] = useTransition();
  const expanded = state === "expanded";
  const org = useCurrentOrg();
  // Inside an organization, or the one visited last.
  const here = orgIdOf(pathname);
  const shown = org && (here === null || here === org.id) ? org : null;
  const sections = shown ? orgSections(shown.entries) : [];
  const label = cn("truncate", "sr-only", expanded && "lg:not-sr-only");
  const link = (active: boolean) =>
    cn(
      "group/link relative rounded-ui text-text-muted hover:bg-surface-muted hover:text-text flex h-11 items-center gap-3 px-3 text-sm font-medium transition-[background-color,color,transform] duration-[var(--motion-fast)] active:scale-[.97]",
      active &&
        "bg-surface-muted text-text before:bg-primary before:absolute before:inset-y-2 before:left-0 before:w-1 before:rounded-full",
    );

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
      <div className="border-border flex h-16 items-center border-b px-4">
        <Link href="/" className="rounded-ui flex min-w-0 items-center gap-2">
          <SiteLogo logos={logos} icon={icon} animated />
          <span className={cn("truncate font-semibold", "sr-only", expanded && "lg:not-sr-only")}>
            {siteName}
          </span>
        </Link>
      </div>

      <div id="primary-nav" className="flex-1 overflow-y-auto p-2">
        <nav aria-label={t("label")}>
          <ul className="flex flex-col gap-1">
            {primaryNav.map((item) => {
              const active = isActive(item, pathname) && !(item.id === "orgs" && sections.length);
              return (
                <li key={item.id}>
                  <Link
                    href={item.href}
                    aria-current={active ? "page" : undefined}
                    title={t(item.labelKey)}
                    className={link(active)}
                  >
                    <NavIcon
                      name={item.icon}
                      className="size-5 shrink-0 transition-transform group-hover/link:scale-110"
                    />
                    <span className={label}>{t(item.labelKey)}</span>
                  </Link>
                </li>
              );
            })}
          </ul>
        </nav>
        {shown ? (
          <nav aria-label={tOrgs("sections")} className="border-border mt-3 border-t pt-3">
            <p
              className={cn(
                "text-text px-3 pb-1 text-xs font-semibold tracking-wide uppercase",
                "sr-only",
                expanded && "lg:not-sr-only lg:block lg:truncate",
              )}
              title={shown.name}
            >
              {shown.name}
            </p>
            {GROUPS.map((g) => {
              const items = sections.filter((s) => s.group === g);
              if (!items.length) return null;
              return (
                <div key={g} className="mt-1">
                  <p
                    className={cn(
                      "text-text-muted px-3 pt-2 pb-1 text-xs",
                      "sr-only",
                      expanded && "lg:not-sr-only lg:block",
                    )}
                  >
                    {t(`group.${g}`)}
                  </p>
                  <ul className="flex flex-col gap-1">
                    {items.map((section) => {
                      const active = inSection(shown.id, section, pathname);
                      const name = t(`section.${section.id}`);
                      return (
                        <li key={section.id}>
                          <Link
                            href={sectionHref(shown.id, section)}
                            aria-current={active ? "page" : undefined}
                            title={name}
                            className={cn(
                              link(active),
                              section.id === "kotha" && "text-primary font-semibold",
                            )}
                          >
                            <SectionIcon
                              name={section.id}
                              className="size-5 shrink-0 transition-transform group-hover/link:scale-110"
                            />
                            <span className={label}>{name}</span>
                          </Link>
                        </li>
                      );
                    })}
                  </ul>
                </div>
              );
            })}
          </nav>
        ) : null}
      </div>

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
