import type { NextRequest } from "next/server";

/**
 * Same-origin proxy to the Rust API (ADR-011). The browser only ever talks to
 * the web origin, so the session cookie stays first-party and SameSite=Lax
 * applies. The API still enforces every check itself; this proxy adds none
 * and removes none.
 *
 * Forwarded: method, path, query, body, and an allowlist of headers
 * (`Authorization` is deliberately not forwarded).
 *
 * Client address: Next.js does NOT add the socket address to X-Forwarded-For
 * (verified 2026-11-27: a forged header passes through unchanged). So this
 * proxy forwards only the LAST entry, which is the one an edge proxy appends.
 * Deployed environments must run an edge proxy that sets X-Forwarded-For to
 * the real client address (Phase 19 release gate). Without one, a client can
 * choose the address the API's per-IP rate limits see; per-email limits are
 * unaffected.
 */

const FORWARD_REQUEST_HEADERS = [
  "accept",
  "accept-language",
  "content-type",
  "cookie",
  "if-none-match",
  "origin",
  "sec-fetch-site",
  "traceparent",
  "user-agent",
  "x-csrf-token",
  // Set by the edge proxy; the API adopts it so one ID spans nginx, web and API.
  "x-request-id",
];

// The API's own security headers travel with its responses, so content it
// serves (such as an SVG logo) keeps its sandbox policy on this origin too.
const FORWARD_RESPONSE_HEADERS = [
  "cache-control",
  "content-disposition",
  "content-security-policy",
  "content-type",
  "etag",
  // Payment providers send the customer back through a redirect.
  "location",
  "referrer-policy",
  "retry-after",
  "set-cookie",
  "x-content-type-options",
  "x-frame-options",
  "x-request-id",
  // Streamed replies: tells the edge proxy not to hold them back.
  "x-accel-buffering",
];

function apiBase(): string {
  return process.env.API_INTERNAL_URL ?? "http://localhost:8110";
}

/** The last X-Forwarded-For entry: the address the nearest trusted proxy saw. */
function clientAddress(request: NextRequest): string | null {
  const forwarded = request.headers.get("x-forwarded-for");
  const last = forwarded?.split(",").at(-1)?.trim();
  return last && last.length <= 45 ? last : null;
}

/**
 * Builds the route handler. `allow` gets the first path segment after
 * `/api/v1/` (for example `auth` or `admin`); paths it refuses answer 404, as
 * if they didn't exist on this site.
 */
export function createApiProxy({ allow }: { allow: (section: string) => boolean }) {
  return async function proxy(
    request: NextRequest,
    { params }: { params: Promise<{ path: string[] }> },
  ): Promise<Response> {
    const { path } = await params;
    // Only plain path segments; never let ".." or encoded slashes through.
    if (
      path.some((segment) => segment === ".." || segment.includes("/") || segment.includes("\\"))
    ) {
      return Response.json(
        { error: { code: "bad_request", message: "Invalid path." } },
        { status: 400 },
      );
    }
    if (!allow(path[0] ?? "")) {
      return Response.json(
        { error: { code: "not_found", message: "Not found." } },
        { status: 404 },
      );
    }
    const target = new URL(`/api/v1/${path.map(encodeURIComponent).join("/")}`, apiBase());
    target.search = request.nextUrl.search;

    const headers = new Headers();
    for (const name of FORWARD_REQUEST_HEADERS) {
      const value = request.headers.get(name);
      if (value !== null) headers.set(name, value);
    }
    const address = clientAddress(request);
    if (address) headers.set("x-forwarded-for", address);

    const hasBody = !["GET", "HEAD"].includes(request.method);
    let upstream: Response;
    try {
      upstream = await fetch(target, {
        method: request.method,
        headers,
        body: hasBody ? await request.arrayBuffer() : null,
        redirect: "manual",
        cache: "no-store",
        // Streamed replies (an agent writing) may take a few minutes.
        signal: AbortSignal.timeout(
          request.headers.get("accept")?.includes("text/event-stream") ? 300_000 : 30_000,
        ),
      });
    } catch {
      return Response.json(
        {
          error: {
            code: "service_unavailable",
            message: "The service is temporarily unavailable.",
          },
        },
        { status: 503 },
      );
    }

    const responseHeaders = new Headers();
    for (const name of FORWARD_RESPONSE_HEADERS) {
      if (name === "set-cookie") {
        for (const cookie of upstream.headers.getSetCookie())
          responseHeaders.append("set-cookie", cookie);
      } else {
        const value = upstream.headers.get(name);
        if (value !== null) responseHeaders.set(name, value);
      }
    }
    return new Response(upstream.body, { status: upstream.status, headers: responseHeaders });
  };
}
