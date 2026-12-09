import "server-only";

import { cookies, headers } from "next/headers";
import { notFound, redirect } from "next/navigation";

import { parseApiError } from "@dhabok/ui/api-error";
import { signInUrl, twoStepUrl } from "./safe-next";
import type { ApiResult, SessionView } from "./types";

function baseUrl(): string {
  return process.env.API_INTERNAL_URL ?? "http://localhost:8110";
}

/**
 * Server-side GET to the API on behalf of the visitor: forwards only their
 * cookies (session) and the edge's request ID. Reads never need CSRF.
 * Never throws: an unreachable API becomes `service_unavailable`.
 */
export async function apiGet<T>(path: string): Promise<ApiResult<T>> {
  const cookieHeader = (await cookies()).toString();
  const requestId = (await headers()).get("x-request-id");
  const forward: Record<string, string> = { accept: "application/json" };
  if (cookieHeader) forward.cookie = cookieHeader;
  if (requestId) forward["x-request-id"] = requestId;

  try {
    const res = await fetch(`${baseUrl()}/api/v1${path}`, {
      headers: forward,
      cache: "no-store",
      signal: AbortSignal.timeout(10_000),
    });
    const body: unknown = await res.json().catch(() => null);
    if (!res.ok) return { ok: false, error: parseApiError(res.status, body) };
    return { ok: true, status: res.status, data: body as T };
  } catch {
    return {
      ok: false,
      error: { status: 503, code: "service_unavailable", fields: [], requestId: null },
    };
  }
}

/** The signed-in visitor's session, or null when signed out. */
export async function getSession(): Promise<SessionView | null> {
  const store = await cookies();
  if (!store.has("dhabok_session")) return null;
  const res = await apiGet<SessionView>("/auth/session");
  return res.ok ? res.data : null;
}

/**
 * The session, or a redirect that returns to `returnTo`: to sign-in when
 * signed out, to two-step verification when it is set up and not yet passed.
 */
export async function requireSession(returnTo: string): Promise<SessionView> {
  const session = await getSession();
  if (!session) redirect(signInUrl(returnTo));
  if (session.mfa_required) redirect(twoStepUrl(returnTo));
  return session;
}

/**
 * A GET for a page: signed-out visitors go to sign-in, and resources the
 * visitor can't see (403/404) render the not-found page, so a page never
 * reveals whether something exists. Other failures are returned to the page.
 */
export async function loadForPage<T>(path: string, returnTo: string): Promise<ApiResult<T>> {
  const res = await apiGet<T>(path);
  if (!res.ok) {
    if (res.error.status === 401) redirect(signInUrl(returnTo));
    if (res.error.code === "mfa_required") redirect(twoStepUrl(returnTo));
    if (res.error.status === 404 || res.error.status === 403) notFound();
  }
  return res;
}
