"use client";

import { Ellipsis, Search, X } from "lucide-react";
import Link from "next/link";
import { usePathname } from "next/navigation";
import { useTranslations } from "next-intl";
import { useEffect, useRef, useState, type ReactNode } from "react";

import { cn } from "@dhabok/ui/cn";
import { isActive, primaryNav } from "@/lib/navigation";
import { GROUPS, inSection, orgIdOf, orgSections, phoneBar, sectionHref } from "@/lib/org-nav";

import { openSearch } from "./command-menu";
import { NavIcon } from "./nav-icon";
import { useCurrentOrg } from "./org-store";
import { SectionIcon } from "./section-icon";

const itemClass =
  "flex h-full min-w-0 flex-1 flex-col items-center justify-center gap-1 px-1 text-xs font-medium text-text-muted transition-[color,transform] duration-[var(--motion-fast)] active:scale-95";

/**
 * Mobile navigation (below 768px). Inside an organization: its overview,
 * goals, Kotha ko (raised, in the middle), approvals and a menu with every
 * section. Elsewhere: the main pages. The menu is a native modal <dialog>:
 * it traps focus and closes on Escape.
 */
export function BottomNav({ more }: { more: ReactNode }) {
  const t = useTranslations("nav");
  const pathname = usePathname();
  const dialogRef = useRef<HTMLDialogElement>(null);
  const [open, setOpen] = useState(false);
  const org = useCurrentOrg();
  const here = orgIdOf(pathname);
  const shown = org && (here === null || here === org.id) ? org : null;
  const inOrg = shown !== null && here === shown.id;
  const sections = shown ? orgSections(shown.entries) : [];

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    if (open && !dialog.open) dialog.showModal();
    if (!open && dialog.open) dialog.close();
  }, [open]);

  return (
    <>
      <nav
        aria-label={t("label")}
        className="border-border bg-surface/95 fixed inset-x-0 bottom-0 z-30 border-t pb-[env(safe-area-inset-bottom)] backdrop-blur-sm md:hidden"
      >
        <ul className="flex h-[var(--bottom-bar)] items-stretch">
          {inOrg && shown
            ? phoneBar(sections).map((section) => {
                const active = inSection(shown.id, section, pathname);
                const name = t(`section.${section.id}`);
                if (section.id === "kotha") {
                  return (
                    <li key={section.id} className="flex min-w-0 flex-1 justify-center">
                      <Link
                        href={sectionHref(shown.id, section)}
                        aria-current={active ? "page" : undefined}
                        className="flex -translate-y-3 flex-col items-center gap-1 text-xs font-semibold transition-transform active:scale-95"
                      >
                        <span className="bg-primary text-primary-fg ring-surface grid size-14 place-items-center rounded-full shadow-[0_4px_18px_color-mix(in_oklab,var(--color-primary)_55%,transparent)] ring-4">
                          <SectionIcon name="kotha" className="size-6" />
                        </span>
                        <span className={cn("max-w-full truncate", active && "text-primary")}>
                          {name}
                        </span>
                      </Link>
                    </li>
                  );
                }
                return (
                  <li key={section.id} className="flex min-w-0 flex-1">
                    <Link
                      href={sectionHref(shown.id, section)}
                      aria-current={active ? "page" : undefined}
                      className={cn(itemClass, active && "text-primary")}
                    >
                      <SectionIcon name={section.id} className="size-5" />
                      <span className="max-w-full truncate">{name}</span>
                    </Link>
                  </li>
                );
              })
            : primaryNav.map((item) => {
                const active = isActive(item, pathname);
                return (
                  <li key={item.id} className="flex min-w-0 flex-1">
                    <Link
                      href={item.href}
                      aria-current={active ? "page" : undefined}
                      className={cn(itemClass, active && "text-primary")}
                    >
                      <NavIcon name={item.icon} className="size-5" />
                      <span className="max-w-full truncate">{t(item.labelKey)}</span>
                    </Link>
                  </li>
                );
              })}
          <li className="flex min-w-0 flex-1">
            <button
              type="button"
              className={itemClass}
              aria-haspopup="dialog"
              aria-expanded={open}
              onClick={() => setOpen(true)}
            >
              <Ellipsis aria-hidden="true" className="size-5" />
              <span className="max-w-full truncate">{inOrg ? t("menu") : t("more")}</span>
            </button>
          </li>
        </ul>
      </nav>

      <dialog
        ref={dialogRef}
        aria-label={inOrg ? t("menu") : t("more")}
        onClose={() => setOpen(false)}
        onClick={(event) => {
          // A tap outside the sheet, or on a link in it, closes it.
          const target = event.target as HTMLElement;
          if (target === event.currentTarget || target.closest("a")) setOpen(false);
        }}
        className="sheet border-border bg-surface text-text m-0 mt-auto max-h-[85dvh] w-full max-w-none overflow-y-auto rounded-t-2xl border p-0 backdrop:bg-black/40 md:hidden"
      >
        <div className="border-border bg-surface sticky top-0 z-10 flex items-center justify-between gap-2 border-b px-4 py-3">
          <span
            aria-hidden="true"
            className="bg-border absolute top-1.5 left-1/2 h-1 w-10 -translate-x-1/2 rounded-full"
          />
          <button
            type="button"
            onClick={() => {
              setOpen(false);
              openSearch();
            }}
            className="rounded-ui border-border bg-surface-muted text-text-muted flex h-11 min-w-0 flex-1 items-center gap-2 border px-3 text-sm"
          >
            <Search aria-hidden="true" className="size-4 shrink-0" />
            <span className="truncate">{t("searchLabel")}</span>
          </button>
          <button
            type="button"
            onClick={() => setOpen(false)}
            className="rounded-ui hover:bg-surface-muted grid size-11 shrink-0 place-items-center"
          >
            <X aria-hidden="true" className="size-5" />
            <span className="sr-only">{t("close")}</span>
          </button>
        </div>

        <div className="flex flex-col gap-5 p-4 pb-[calc(1rem+env(safe-area-inset-bottom))]">
          {shown
            ? GROUPS.map((g) => {
                const items = sections.filter((s) => s.group === g);
                if (!items.length) return null;
                return (
                  <section key={g} aria-label={t(`group.${g}`)}>
                    <h2 className="text-text-muted mb-2 text-xs font-semibold tracking-wide uppercase">
                      {g === "work" ? shown.name : t(`group.${g}`)}
                    </h2>
                    <ul className="grid grid-cols-3 gap-2 sm:grid-cols-4">
                      {items.map((section) => {
                        const active = inSection(shown.id, section, pathname);
                        return (
                          <li key={section.id}>
                            <Link
                              href={sectionHref(shown.id, section)}
                              aria-current={active ? "page" : undefined}
                              className={cn(
                                "rounded-ui border-border bg-surface hover:bg-surface-muted flex h-20 flex-col items-center justify-center gap-1.5 border px-1 text-center text-xs font-medium transition-transform active:scale-95",
                                active && "border-primary text-primary",
                              )}
                            >
                              <SectionIcon name={section.id} className="size-6" />
                              <span className="line-clamp-2">{t(`section.${section.id}`)}</span>
                            </Link>
                          </li>
                        );
                      })}
                    </ul>
                  </section>
                );
              })
            : null}

          <section aria-label={t("group.everywhere")}>
            <h2 className="text-text-muted mb-2 text-xs font-semibold tracking-wide uppercase">
              {t("group.everywhere")}
            </h2>
            <ul className="grid grid-cols-3 gap-2 sm:grid-cols-4">
              {primaryNav.map((item) => (
                <li key={item.id}>
                  <Link
                    href={item.href}
                    className="rounded-ui border-border bg-surface hover:bg-surface-muted flex h-20 flex-col items-center justify-center gap-1.5 border px-1 text-center text-xs font-medium transition-transform active:scale-95"
                  >
                    <NavIcon name={item.icon} className="size-6" />
                    <span className="line-clamp-2">
                      {item.id === "orgs" && shown ? t("switchOrg") : t(item.labelKey)}
                    </span>
                  </Link>
                </li>
              ))}
            </ul>
          </section>

          <section aria-label={t("group.settings")}>
            <h2 className="text-text-muted mb-2 text-xs font-semibold tracking-wide uppercase">
              {t("group.settings")}
            </h2>
            {more}
          </section>
        </div>
      </dialog>
    </>
  );
}
