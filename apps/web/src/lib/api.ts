import "server-only";

/**
 * Server-side client for the Rust API. The browser never calls the API
 * directly in Phase 1; the Next.js server does, using API_INTERNAL_URL.
 */

export type CheckStatus = "up" | "down";

export interface DependencyStatus {
  name: string;
  status: CheckStatus;
}

export type Readiness =
  | { kind: "ok"; ready: boolean; checks: DependencyStatus[]; requestId: string | null }
  | { kind: "unreachable"; requestId: string | null };

function baseUrl(): string {
  return process.env.API_INTERNAL_URL ?? "http://localhost:8110";
}

function isDependency(value: unknown): value is DependencyStatus {
  if (typeof value !== "object" || value === null) return false;
  const v = value as Record<string, unknown>;
  return typeof v.name === "string" && (v.status === "up" || v.status === "down");
}

/** Fetches `/api/v1/ready`. Any failure becomes `unreachable`, never a throw. */
export async function getReadiness(timeoutMs = 3000): Promise<Readiness> {
  try {
    const res = await fetch(`${baseUrl()}/api/v1/ready`, {
      cache: "no-store",
      signal: AbortSignal.timeout(timeoutMs),
      headers: { accept: "application/json" },
    });
    const requestId = res.headers.get("x-request-id");
    const body: unknown = await res.json();
    const checks =
      typeof body === "object" &&
      body !== null &&
      Array.isArray((body as { checks?: unknown }).checks)
        ? ((body as { checks: unknown[] }).checks.filter(isDependency) as DependencyStatus[])
        : null;
    if (!checks) return { kind: "unreachable", requestId };
    return { kind: "ok", ready: res.ok, checks, requestId };
  } catch {
    return { kind: "unreachable", requestId: null };
  }
}
