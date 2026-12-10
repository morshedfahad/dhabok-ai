"use client";

import { Bell, CircleHelp, CornerDownLeft, Search } from "lucide-react";
import { usePathname, useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";

import { cn } from "@dhabok/ui/cn";
import { primaryNav } from "@/lib/navigation";
import { matches, orgIdOf, orgSections, sectionHref } from "@/lib/org-nav";

import { NavIcon } from "./nav-icon";
import { useCurrentOrg } from "./org-store";
import { SectionIcon } from "./section-icon";

const OPEN_EVENT = "dhabok:search";

/** Opens search from anywhere (the phone menu uses it). */
export function openSearch() {
  window.dispatchEvent(new Event(OPEN_EVENT));
}

interface Item {
  href: string;
  label: string;
  group: string;
  icon: ReactNode;
}

/**
 * Search for any page: a button in the header, Ctrl+K or ⌘K, or "/" when
 * not typing. Type part of a name, move with the arrow keys, open with
 * Enter. A native modal <dialog>, so focus stays inside and Escape closes.
 */
export function CommandMenu() {
  const t = useTranslations("nav");
  const router = useRouter();
  const pathname = usePathname();
  const org = useCurrentOrg();
  const dialogRef = useRef<HTMLDialogElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const listId = useId();

  const here = orgIdOf(pathname);
  const shown = org && (here === null || here === org.id) ? org : null;

  const items = useMemo<Item[]>(() => {
    const out: Item[] = [];
    if (shown) {
      for (const s of orgSections(shown.entries)) {
        out.push({
          href: sectionHref(shown.id, s),
          label: t(`section.${s.id}`),
          group: shown.name,
          icon: <SectionIcon name={s.id} className="size-4" />,
        });
      }
    }
    for (const item of primaryNav) {
      out.push({
        href: item.href,
        label: t(item.labelKey),
        group: t("group.everywhere"),
        icon: <NavIcon name={item.icon} className="size-4" />,
      });
    }
    out.push(
      {
        href: "/notifications",
        label: t("notifications"),
        group: t("group.everywhere"),
        icon: <Bell aria-hidden="true" className="size-4" />,
      },
      {
        href: "/help",
        label: t("help"),
        group: t("group.everywhere"),
        icon: <CircleHelp aria-hidden="true" className="size-4" />,
      },
    );
    return out;
  }, [shown, t]);

  const found = items.filter((i) => matches(`${i.label} ${i.group}`, query));
  const active = Math.min(index, Math.max(found.length - 1, 0));

  function show() {
    setQuery("");
    setIndex(0);
    setOpen(true);
  }

  useEffect(() => {
    function show() {
      setQuery("");
      setIndex(0);
      setOpen(true);
    }
    function onKey(event: KeyboardEvent) {
      const typing =
        event.target instanceof HTMLElement &&
        (event.target.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(event.target.tagName));
      if (
        (event.key === "k" && (event.ctrlKey || event.metaKey)) ||
        (event.key === "/" && !typing)
      ) {
        event.preventDefault();
        show();
      }
    }
    window.addEventListener("keydown", onKey);
    window.addEventListener(OPEN_EVENT, show);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener(OPEN_EVENT, show);
    };
  }, []);

  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    if (open && !dialog.open) {
      dialog.showModal();
      inputRef.current?.focus();
    }
    if (!open && dialog.open) dialog.close();
  }, [open]);

  function go(item: Item | undefined) {
    if (!item) return;
    setOpen(false);
    router.push(item.href);
  }

  return (
    <>
      <button
        type="button"
        onClick={show}
        aria-haspopup="dialog"
        className="rounded-ui border-border hover:bg-surface-muted text-text-muted flex h-11 items-center gap-2 px-3 text-sm md:min-w-56 md:border"
      >
        <Search aria-hidden="true" className="size-5 shrink-0 md:size-4" />
        <span className="sr-only md:not-sr-only md:flex-1 md:text-left">{t("search")}</span>
        <kbd className="border-border bg-surface-muted hidden rounded border px-1.5 font-sans text-xs md:inline">
          Ctrl K
        </kbd>
      </button>

      <dialog
        ref={dialogRef}
        aria-label={t("searchLabel")}
        onClose={() => setOpen(false)}
        onClick={(event) => {
          if (event.target === event.currentTarget) setOpen(false);
        }}
        className="pop border-border bg-surface text-text mx-auto mt-[10dvh] w-[min(36rem,calc(100%-2rem))] rounded-2xl border p-0 shadow-2xl backdrop:bg-black/40 backdrop:backdrop-blur-[2px]"
      >
        <div className="border-border flex items-center gap-2 border-b px-4">
          <Search aria-hidden="true" className="text-text-muted size-5 shrink-0" />
          <input
            ref={inputRef}
            type="search"
            role="combobox"
            aria-expanded="true"
            aria-controls={listId}
            aria-activedescendant={found.length ? `${listId}-${active}` : undefined}
            aria-label={t("searchLabel")}
            placeholder={t("searchPlaceholder")}
            value={query}
            onChange={(e) => {
              setQuery(e.target.value);
              setIndex(0);
            }}
            onKeyDown={(e) => {
              if (e.key === "ArrowDown") {
                e.preventDefault();
                setIndex((active + 1) % Math.max(found.length, 1));
              } else if (e.key === "ArrowUp") {
                e.preventDefault();
                setIndex((active - 1 + found.length) % Math.max(found.length, 1));
              } else if (e.key === "Enter") {
                e.preventDefault();
                go(found[active]);
              }
            }}
            className="h-14 min-w-0 flex-1 bg-transparent text-base outline-none"
          />
        </div>
        <ul
          id={listId}
          role="listbox"
          aria-label={t("searchLabel")}
          className="max-h-[55dvh] overflow-y-auto p-2"
        >
          {found.map((item, i) => (
            <li
              key={item.href}
              id={`${listId}-${i}`}
              role="option"
              aria-selected={i === active}
              onMouseMove={() => setIndex(i)}
              onClick={() => go(item)}
              className={cn(
                "rounded-ui flex min-h-11 cursor-pointer items-center gap-3 px-3 text-sm",
                i === active && "bg-surface-muted",
              )}
            >
              <span className="text-text-muted grid size-8 shrink-0 place-items-center">
                {item.icon}
              </span>
              <span className="min-w-0 flex-1 truncate font-medium">{item.label}</span>
              <span className="text-text-muted max-w-32 truncate text-xs">{item.group}</span>
              {i === active ? (
                <CornerDownLeft aria-hidden="true" className="text-text-muted size-4 shrink-0" />
              ) : null}
            </li>
          ))}
          {found.length === 0 ? (
            <li className="text-text-muted px-3 py-6 text-center text-sm">{t("noResults")}</li>
          ) : null}
        </ul>
        <p className="border-border text-text-muted hidden border-t px-4 py-2 text-xs md:block">
          {t("searchHint")}
        </p>
      </dialog>
    </>
  );
}
