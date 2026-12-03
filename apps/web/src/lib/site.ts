import "server-only";

import { cache } from "react";

import { type SiteConfig, fallbackSite, parseSite } from "./site-config";

/**
 * The site configuration from the Admin Portal (`GET /api/v1/site`): name,
 * languages and sign-up policy. Fetched at most every 15 seconds; if the API
 * can't be reached, the built-in defaults keep the site usable.
 */
export const getSite = cache(async (): Promise<SiteConfig> => {
  const base = process.env.API_INTERNAL_URL ?? "http://localhost:8110";
  try {
    const res = await fetch(`${base}/api/v1/site`, {
      headers: { accept: "application/json" },
      next: { revalidate: 15 },
      signal: AbortSignal.timeout(3_000),
    });
    if (!res.ok) return fallbackSite;
    return parseSite(await res.json());
  } catch {
    return fallbackSite;
  }
});
