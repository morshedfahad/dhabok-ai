import { type NextRequest, NextResponse } from "next/server";

import { contentSecurityPolicy, makeNonce } from "@dhabok/ui/csp";

/**
 * Gives every page a fresh nonce and the matching Content Security Policy.
 * Next.js reads the nonce from the request's policy and adds it to its own
 * scripts; `x-nonce` passes it to the layout for the brand <style> element.
 */
export function proxy(request: NextRequest) {
  const nonce = makeNonce();
  const policy = contentSecurityPolicy(nonce, process.env.NODE_ENV === "development");

  const headers = new Headers(request.headers);
  headers.set("x-nonce", nonce);
  headers.set("Content-Security-Policy", policy);

  const response = NextResponse.next({ request: { headers } });
  response.headers.set("Content-Security-Policy", policy);
  return response;
}

export const config = {
  // Pages only: the API sets its own policy, and static files run no script.
  matcher: [
    {
      source: "/((?!api/|_next/static/|_next/image|favicon.ico).*)",
      missing: [
        { type: "header", key: "next-router-prefetch" },
        { type: "header", key: "purpose", value: "prefetch" },
      ],
    },
  ],
};
