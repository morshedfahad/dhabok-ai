import "server-only";

import { parseApiError } from "@dhabok/ui/api-error";
import { safeNext } from "@dhabok/ui/safe-next";
import { cookies, headers } from "next/headers";
import { redirect } from "next/navigation";
import { cache } from "react";

import type { ApiResult, StaffView } from "./types";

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

/** Where the visitor stands with the admin site. */
export type StaffState =
  | { kind: "signed-out" }
  | { kind: "not-staff" }
  | { kind: "needs-two-step" }
  | { kind: "staff"; staff: StaffView }
  | { kind: "unavailable" };

/**
 * Asks the API once per request (`GET /admin/me`), which checks session,
 * staff role and two-step verification in that order.
 */
export const getStaffState = cache(async (): Promise<StaffState> => {
  if (!(await cookies()).has("dhabok_session")) return { kind: "signed-out" };
  const res = await apiGet<StaffView>("/admin/me");
  if (res.ok) return { kind: "staff", staff: res.data };
  if (res.error.status === 401) return { kind: "signed-out" };
  if (res.error.code === "mfa_required") return { kind: "needs-two-step" };
  if (res.error.code === "forbidden") return { kind: "not-staff" };
  return { kind: "unavailable" };
});

/** A path with `?next=` so the visitor comes back to `returnTo`. */
export function withNext(path: string, returnTo: string): string {
  return `${path}?next=${encodeURIComponent(safeNext(returnTo, "/"))}`;
}

/**
 * The staff member for an admin page. Everyone else is sent where they can
 * continue: sign-in, two-step verification, or the "no access" page.
 */
export async function requireStaff(returnTo: string): Promise<StaffView | null> {
  const state = await getStaffState();
  switch (state.kind) {
    case "staff":
      return state.staff;
    case "signed-out":
      return redirect(withNext("/sign-in", returnTo));
    case "needs-two-step":
      return redirect(withNext("/two-step", returnTo));
    case "not-staff":
      return redirect("/no-access");
    case "unavailable":
      return null;
  }
}
