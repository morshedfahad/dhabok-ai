import { cn } from "@dhabok/ui/cn";
import { SiteLogo } from "@dhabok/ui/site-logo";
import { Settings2 } from "lucide-react";
import Link from "next/link";
import { getTranslations } from "next-intl/server";
import type { ReactNode } from "react";

import { SignOutButton } from "@/components/auth/sign-out-button";
import { type NavIconName, visibleNav } from "@/lib/permissions";
import type { Preferences as Prefs } from "@/lib/preferences";
import { getStaffState } from "@/lib/server-api";
import { getIcon } from "@/lib/site-brand";

import { AdminNav, type NavLink } from "./admin-nav";
import { Preferences } from "./preferences";

/**
 * The admin frame. Staff with a verified session get the section menu (a
 * sidebar from 768px, a scrolling row below that); everyone else sees only
 * the header, on the sign-in and two-step pages.
 */
export async function AdminShell({ prefs, children }: { prefs: Prefs; children: ReactNode }) {
  const t = await getTranslations();
  const state = await getStaffState();
  const icon = await getIcon();
  const staff = state.kind === "staff" ? state.staff : null;
  const labels: Record<NavIconName, string> = {
    overview: t("nav.overview"),
    users: t("nav.users"),
    organizations: t("nav.organizations"),
    roles: t("nav.roles"),
    modules: t("nav.modules"),
    bundles: t("nav.bundles"),
    markets: t("nav.markets"),
    ai: t("nav.ai"),
    agentTemplates: t("nav.agentTemplates"),
    knowledge: t("nav.knowledge"),
    workflows: t("nav.workflows"),
    workflowTemplates: t("nav.workflowTemplates"),
    tools: t("nav.tools"),
    capabilities: t("nav.capabilities"),
    departmentTemplates: t("nav.departmentTemplates"),
    workforce: t("nav.workforce"),
    credits: t("nav.credits"),
    payments: t("nav.payments"),
    monitoring: t("nav.monitoring"),
    settings: t("nav.settings"),
    languages: t("nav.languages"),
    branding: t("nav.branding"),
    emails: t("nav.emails"),
    help: t("nav.help"),
    support: t("nav.support"),
    audit: t("nav.audit"),
  };
  const nav: NavLink[] = staff
    ? visibleNav(staff).map(({ id, href, group }) => ({
        id,
        href,
        label: labels[id],
        ...(group === "start" ? {} : { group: t(`navGroup.${group}`) }),
      }))
    : [];

  return (
    <div className="min-h-dvh">
      <a
        href="#main"
        className="rounded-ui bg-primary text-primary-fg sr-only z-50 px-4 py-2 focus:not-sr-only focus:fixed focus:top-2 focus:left-2"
      >
        {t("app.skipToContent")}
      </a>

      <header className="border-border bg-surface/95 sticky top-0 z-20 border-b backdrop-blur-sm">
        <div className="flex h-16 items-center justify-between gap-3 px-4 md:px-6">
          <Link href="/" className="flex min-w-0 items-center gap-2 font-semibold">
            <SiteLogo logos={{ light: null, dark: null }} icon={icon} />
            <span className="truncate">{t("app.name")}</span>
            <span className="rounded-ui border-border text-text-muted border px-2 py-0.5 text-xs font-medium">
              {t("app.admin")}
            </span>
          </Link>
          <div className="flex shrink-0 items-center gap-2">
            {staff ? (
              <>
                <span className="text-text-muted hidden max-w-48 truncate text-sm lg:block">
                  {staff.user.display_name}
                </span>
                <SignOutButton />
              </>
            ) : null}
            <details className="relative">
              <summary className="rounded-ui border-border hover:bg-surface-muted flex h-11 cursor-pointer list-none items-center gap-2 border px-3 text-sm [&::-webkit-details-marker]:hidden">
                <Settings2 aria-hidden="true" className="size-4" />
                <span className="sr-only sm:not-sr-only">{t("preferences.title")}</span>
              </summary>
              <div className="rounded-ui border-border bg-surface absolute right-0 mt-2 w-72 max-w-[calc(100vw-2rem)] border p-4 shadow-lg">
                <Preferences theme={prefs.theme} locale={prefs.locale} />
              </div>
            </details>
          </div>
        </div>
        {nav.length > 0 ? (
          <div className="border-border border-t md:hidden">
            <AdminNav items={nav} label={t("nav.label")} variant="bar" />
          </div>
        ) : null}
      </header>

      <div className="flex">
        {nav.length > 0 ? (
          <aside className="border-border bg-surface sticky top-16 hidden h-[calc(100dvh-4rem)] w-56 shrink-0 overflow-y-auto border-r p-2 md:block">
            <AdminNav items={nav} label={t("nav.label")} variant="sidebar" />
          </aside>
        ) : null}
        <main
          id="main"
          tabIndex={-1}
          className={cn("mx-auto w-full max-w-6xl min-w-0 flex-1 px-4 py-6 md:px-6 md:py-8")}
        >
          {children}
        </main>
      </div>
    </div>
  );
}
