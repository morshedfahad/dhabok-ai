"use client";

import { Ellipsis, X } from "lucide-react";
import Link from "next/link";
import { usePathname } from "next/navigation";
import { useTranslations } from "next-intl";
import { useEffect, useRef, useState, type ReactNode } from "react";

import { cn } from "@dhabok/ui/cn";
import { isActive, primaryNav } from "@/lib/navigation";

import { NavIcon } from "./nav-icon";

const itemClass =
  "flex h-full min-w-0 flex-1 flex-col items-center justify-center gap-1 px-1 text-xs font-medium text-text-muted";

/**
 * Mobile navigation (below 768px): primary destinations plus "More", which
 * opens a modal sheet. The native <dialog> traps focus and closes on Escape.
 */
export function BottomNav({ more }: { more: ReactNode }) {
  const t = useTranslations("nav");
  const pathname = usePathname();
  const dialogRef = useRef<HTMLDialogElement>(null);
  const [open, setOpen] = useState(false);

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
        className="border-border bg-surface fixed inset-x-0 bottom-0 z-30 border-t pb-[env(safe-area-inset-bottom)] md:hidden"
      >
        <ul className="flex h-[var(--bottom-bar)] items-stretch">
          {primaryNav.map((item) => {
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
              <span className="max-w-full truncate">{t("more")}</span>
            </button>
          </li>
        </ul>
      </nav>

      <dialog
        ref={dialogRef}
        aria-label={t("more")}
        onClose={() => setOpen(false)}
        onClick={(event) => {
          if (event.target === event.currentTarget) setOpen(false);
        }}
        className="border-border bg-surface text-text m-0 mt-auto w-full max-w-none rounded-t-2xl border p-0 backdrop:bg-black/40 md:hidden"
      >
        <div className="border-border flex items-center justify-between border-b px-4 py-3">
          <h2 className="text-base font-semibold">{t("more")}</h2>
          <button
            type="button"
            onClick={() => setOpen(false)}
            className="rounded-ui hover:bg-surface-muted grid size-11 place-items-center"
          >
            <X aria-hidden="true" className="size-5" />
            <span className="sr-only">{t("close")}</span>
          </button>
        </div>
        <div className="p-4 pb-[calc(1rem+env(safe-area-inset-bottom))]">{more}</div>
      </dialog>
    </>
  );
}
