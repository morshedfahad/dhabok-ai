import { SiteLogo } from "@dhabok/ui/site-logo";
import { Bell, CircleHelp, Settings2, UserRound } from "lucide-react";
import Link from "next/link";
import { getTranslations } from "next-intl/server";
import type { ReactNode } from "react";

import { SignOutButton } from "@/components/auth/token-forms";
import { buttonVariants } from "@dhabok/ui/button";
import { cn } from "@dhabok/ui/cn";
import type { Preferences as Prefs } from "@/lib/preferences";
import { apiGet, getSession } from "@/lib/server-api";
import type { NotificationList } from "@/lib/types";
import { getSite } from "@/lib/site";

import { BottomNav } from "./bottom-nav";
import { CommandMenu } from "./command-menu";
import { PageIn } from "./page-in";
import { Preferences } from "./preferences";
import { Sidebar } from "./sidebar";

/** The responsive application frame: sidebar (≥768px) or bottom bar (<768px). */
export async function AppShell({ prefs, children }: { prefs: Prefs; children: ReactNode }) {
  const t = await getTranslations();
  const preferences = <Preferences theme={prefs.theme} locale={prefs.locale} />;
  const expanded = prefs.sidebar === "expanded";
  const user = (await getSession())?.user ?? null;
  const notes = user ? await apiGet<NotificationList>("/notifications?limit=0") : null;
  const unread = notes?.ok ? notes.data.unread : 0;
  const site = await getSite();
  const siteName = site.name;

  return (
    <div className="min-h-dvh">
      <a
        href="#main"
        className="rounded-ui bg-primary text-primary-fg sr-only z-50 px-4 py-2 focus:not-sr-only focus:fixed focus:top-2 focus:left-2"
      >
        {t("app.skipToContent")}
      </a>

      <Sidebar
        initialState={prefs.sidebar}
        siteName={siteName}
        logos={site.logos}
        icon={site.icon}
      />

      <div
        className={cn(
          "flex min-h-dvh min-w-0 flex-col md:pl-[var(--sidebar-collapsed)]",
          expanded && "lg:pl-[var(--sidebar-expanded)]",
        )}
      >
        <header className="border-border bg-surface/95 sticky top-0 z-20 flex h-16 items-center justify-between gap-4 border-b px-4 backdrop-blur-sm md:px-6">
          <div className="flex min-w-0 items-center gap-2">
            <Link href="/" className="rounded-ui flex min-w-0 items-center gap-2 md:hidden">
              <SiteLogo logos={site.logos} icon={site.icon} animated />
              <span className="truncate font-semibold">{siteName}</span>
            </Link>
            <p className="text-text-muted hidden truncate text-sm md:block">{t("app.tagline")}</p>
          </div>
          <div className="flex shrink-0 items-center gap-1 sm:gap-2">
            {user ? <CommandMenu /> : null}
            <Link
              href="/help"
              aria-label={t("nav.help")}
              className="rounded-ui hover:bg-surface-muted flex h-11 items-center gap-2 px-3 text-sm"
            >
              <CircleHelp aria-hidden="true" className="size-4 shrink-0" />
              <span className="hidden lg:inline">{t("nav.help")}</span>
            </Link>
            {user ? (
              <>
                <Link
                  href="/notifications"
                  aria-label={
                    unread > 0
                      ? t("nav.notificationsUnread", { n: unread })
                      : t("nav.notifications")
                  }
                  className="rounded-ui hover:bg-surface-muted relative grid size-11 place-items-center"
                >
                  <Bell aria-hidden="true" className="size-5" />
                  {unread > 0 ? (
                    <span
                      aria-hidden="true"
                      className="bg-primary text-primary-fg absolute top-1 right-1 grid h-5 min-w-5 place-items-center rounded-full px-1 text-xs font-semibold"
                    >
                      {unread > 99 ? "99+" : unread}
                    </span>
                  ) : null}
                </Link>
                <Link
                  href="/account"
                  className="rounded-ui hover:bg-surface-muted hidden h-11 max-w-48 items-center gap-2 px-3 text-sm sm:flex"
                >
                  <UserRound aria-hidden="true" className="size-4 shrink-0" />
                  <span className="truncate">{user.display_name}</span>
                </Link>
                <SignOutButton />
              </>
            ) : (
              <Link href="/sign-in" className={buttonVariants({ size: "sm" })}>
                {t("auth.signIn")}
              </Link>
            )}
            <details className="relative hidden md:block">
              <summary className="rounded-ui border-border hover:bg-surface-muted flex h-11 cursor-pointer list-none items-center gap-2 border px-3 text-sm [&::-webkit-details-marker]:hidden">
                <Settings2 aria-hidden="true" className="size-4" />
                {t("preferences.title")}
              </summary>
              <div className="rounded-ui border-border bg-surface absolute right-0 mt-2 w-72 border p-4 shadow-lg">
                {preferences}
              </div>
            </details>
          </div>
        </header>

        <main
          id="main"
          tabIndex={-1}
          className="mx-auto w-full max-w-5xl min-w-0 flex-1 px-4 py-6 pb-[calc(var(--bottom-bar)+1.5rem)] md:px-6 md:pb-8"
        >
          <PageIn>{children}</PageIn>
        </main>
      </div>

      <BottomNav more={preferences} />
    </div>
  );
}
