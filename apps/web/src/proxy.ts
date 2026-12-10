import { type NextRequest, NextResponse } from "next/server";

import { contentSecurityPolicy, makeNonce } from "@dhabok/ui/csp";

const EMBED = /^\/embed\/chat\/([A-Za-z0-9_-]{20,64})\/?$/;
/** A shop's storefront and its buyers' order pages: no app frame. */
const SHOP = /^\/shop\/[A-Za-z0-9_-]{20,64}(\/|$)/;

/**
 * The sites a chat box may be shown on, for `frame-ancestors`; none when it
 * is unknown, switched off or the API can't be reached.
 */
async function embedOrigins(key: string): Promise<string[]> {
  const base = process.env.API_INTERNAL_URL ?? "http://localhost:8110";
  try {
    const res = await fetch(`${base}/api/v1/public/chat/${key}`, {
      cache: "no-store",
      signal: AbortSignal.timeout(3000),
    });
    if (!res.ok) return [];
    const body = (await res.json()) as { allowed_origins?: unknown };
    return Array.isArray(body.allowed_origins)
      ? body.allowed_origins.filter((o): o is string => typeof o === "string")
      : [];
  } catch {
    return [];
  }
}

/**
 * Gives every page a fresh nonce and the matching Content Security Policy.
 * Next.js reads the nonce from the request's policy and adds it to its own
 * scripts; `x-nonce` passes it to the layout for the brand <style> element.
 * A chat box page (`/embed/chat/<key>`) may be framed by the sites its
 * business lists, and is drawn without the app's frame (`x-embed`).
 */
export async function proxy(request: NextRequest) {
  const nonce = makeNonce();
  const embed = EMBED.exec(request.nextUrl.pathname);
  const origins = embed?.[1] ? await embedOrigins(embed[1]) : [];
  const policy = contentSecurityPolicy(nonce, process.env.NODE_ENV === "development", origins);

  const headers = new Headers(request.headers);
  headers.set("x-nonce", nonce);
  headers.set("Content-Security-Policy", policy);
  if (embed || SHOP.test(request.nextUrl.pathname)) headers.set("x-embed", "1");
  else headers.delete("x-embed");

  const response = NextResponse.next({ request: { headers } });
  response.headers.set("Content-Security-Policy", policy);
  return response;
}

export const config = {
  // Pages only: the API sets its own policy, and static files run no script.
  matcher: [
    {
      source: "/((?!api/|_next/static/|_next/image|favicon.ico|widget.js).*)",
      missing: [
        { type: "header", key: "next-router-prefetch" },
        { type: "header", key: "purpose", value: "prefetch" },
      ],
    },
  ],
};
