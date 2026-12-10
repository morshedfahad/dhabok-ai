"use client";

import { Search } from "lucide-react";
import Link from "next/link";
import { useTranslations } from "next-intl";
import { useState } from "react";

import { searchSections } from "@/lib/attention";

/** Finds an admin section by its name or what is in it. */
export function SettingsSearch({
  sections,
}: {
  sections: { href: string; label: string; keywords: string }[];
}) {
  const t = useTranslations("overview");
  const [query, setQuery] = useState("");
  const hits = searchSections(sections, query);

  return (
    <div role="search" className="flex flex-col gap-2">
      <label htmlFor="settings-search" className="font-semibold">
        {t("searchLabel")}
      </label>
      <div className="relative">
        <Search
          aria-hidden="true"
          className="text-text-muted pointer-events-none absolute top-1/2 left-3 size-4 -translate-y-1/2"
        />
        <input
          id="settings-search"
          type="search"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          placeholder={t("searchPlaceholder")}
          autoComplete="off"
          className="rounded-ui border-border bg-surface h-11 w-full border pr-3 pl-9"
        />
      </div>
      {query.trim() ? (
        <>
          <p role="status" className="text-text-muted text-sm">
            {t("searchResults", { n: hits.length })}
          </p>
          {hits.length > 0 ? (
            <ul className="rounded-ui border-border divide-border divide-y border">
              {hits.map((h) => (
                <li key={h.href}>
                  <Link
                    href={h.href}
                    prefetch={false}
                    className="hover:bg-surface-muted flex min-h-11 flex-col justify-center px-3 py-2"
                  >
                    <span className="font-medium">{h.label}</span>
                    <span className="text-text-muted line-clamp-1 text-sm">{h.keywords}</span>
                  </Link>
                </li>
              ))}
            </ul>
          ) : null}
        </>
      ) : null}
    </div>
  );
}
