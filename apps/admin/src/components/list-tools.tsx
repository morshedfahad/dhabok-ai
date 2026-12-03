import { Alert } from "@dhabok/ui/alert";
import { Button, buttonVariants } from "@dhabok/ui/button";
import { cn } from "@dhabok/ui/cn";
import { Search } from "lucide-react";
import Link from "next/link";
import { getTranslations } from "next-intl/server";

/** A plain GET search form, so results have a shareable URL and work without JavaScript. */
export async function SearchForm({ label, value }: { label: string; value: string }) {
  const t = await getTranslations("common");
  return (
    <form role="search" method="get" className="flex w-full max-w-xl items-end gap-2">
      <div className="flex min-w-0 flex-1 flex-col gap-1.5">
        <label htmlFor="q" className="text-sm font-medium">
          {label}
        </label>
        <input
          id="q"
          name="q"
          type="search"
          defaultValue={value}
          maxLength={200}
          className="rounded-ui border-border bg-surface text-text h-11 w-full border px-3 text-base focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-[var(--focus)]"
        />
      </div>
      <Button type="submit" variant="outline">
        <Search aria-hidden="true" className="size-4" />
        {t("search")}
      </Button>
    </form>
  );
}

/** Previous / next links for offset pages, keeping the search text. */
export async function Pager({
  page,
  total,
  pageSize,
  query,
}: {
  page: number;
  total: number;
  pageSize: number;
  query: string;
}) {
  const t = await getTranslations("common");
  const pages = Math.max(1, Math.ceil(total / pageSize));
  if (pages <= 1) return null;
  const href = (p: number) => {
    const params = new URLSearchParams();
    if (query) params.set("q", query);
    if (p > 1) params.set("page", String(p));
    const s = params.toString();
    return s ? `?${s}` : "?";
  };
  const link = buttonVariants({ variant: "outline", size: "sm" });
  return (
    <nav aria-label={t("pagination")} className="flex flex-wrap items-center gap-3">
      {page > 1 ? (
        <Link href={href(page - 1)} className={link}>
          {t("previous")}
        </Link>
      ) : null}
      <span className="text-text-muted text-sm">{t("pageInfo", { page, pages })}</span>
      {page < pages ? (
        <Link href={href(page + 1)} className={link}>
          {t("next")}
        </Link>
      ) : null}
    </nav>
  );
}

/** Shown in place of a section the staff member's role doesn't include. */
export async function NoPermission() {
  const t = await getTranslations("common");
  return <Alert tone="info">{t("noPermission")}</Alert>;
}

/** Shown when the API couldn't answer. */
export async function LoadFailed() {
  const t = await getTranslations("common");
  return <Alert tone="danger">{t("loadFailed")}</Alert>;
}

/** A small status label. Unknown statuses show as sent by the API. */
export async function StatusBadge({ status }: { status: string }) {
  const t = await getTranslations("status");
  const label = t.has(status as "active") ? t(status as "active") : status;
  return (
    <span
      className={cn(
        "rounded-ui inline-flex items-center border px-2 py-0.5 text-xs font-medium whitespace-nowrap",
        status === "active"
          ? "border-success/40 bg-success-bg text-success"
          : "border-danger/40 bg-danger-bg text-danger",
      )}
    >
      {label}
    </span>
  );
}

/** Reads `?page=` as a positive whole number. */
export function pageNumber(value: string | string[] | undefined): number {
  const raw = Array.isArray(value) ? value[0] : value;
  const n = Number.parseInt(raw ?? "1", 10);
  return Number.isFinite(n) && n > 0 && n < 100_000 ? n : 1;
}

/** Reads `?q=` as trimmed text. */
export function queryText(value: string | string[] | undefined): string {
  const raw = Array.isArray(value) ? value[0] : value;
  return (raw ?? "").trim().slice(0, 200);
}
