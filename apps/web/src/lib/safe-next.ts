/**
 * Validates a `?next=` return path so sign-in can't be turned into an open
 * redirect. Only same-site absolute paths are allowed; anything else becomes
 * the fallback.
 */
export function safeNext(value: string | string[] | null | undefined, fallback = "/orgs"): string {
  const raw = Array.isArray(value) ? value[0] : value;
  if (!raw || raw.length > 512) return fallback;
  if (!raw.startsWith("/") || raw.startsWith("//") || raw.startsWith("/\\")) return fallback;
  // Reject control characters and backslashes, which some browsers treat as "/".
  if (/[\u0000-\u001f\u007f\\]/.test(raw)) return fallback;
  return raw;
}

/** A sign-in URL that returns to `path` afterwards. */
export function signInUrl(path: string): string {
  return `/sign-in?next=${encodeURIComponent(safeNext(path, "/orgs"))}`;
}
