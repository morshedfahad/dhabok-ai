import { safeNext as checkedNext } from "@dhabok/ui/safe-next";

/** A safe `?next=` path (see `@dhabok/ui/safe-next`), defaulting to the organization list. */
export function safeNext(value: string | string[] | null | undefined, fallback = "/orgs"): string {
  return checkedNext(value, fallback);
}

/** A sign-in URL that returns to `path` afterwards. */
export function signInUrl(path: string): string {
  return `/sign-in?next=${encodeURIComponent(safeNext(path, "/orgs"))}`;
}
