import "server-only";

import { DEFAULT_ICON, type IconBrand, iconVersion, parseIcon } from "@dhabok/ui/brand";
import { type IconContext, iconLinks } from "@dhabok/ui/brand-icons";
import { cache } from "react";

const apiBase = () => process.env.API_INTERNAL_URL ?? "http://localhost:8110";

/** The app icon set in Branding; the built-in one if the API can't be reached. */
export const getIcon = cache(async (): Promise<IconBrand> => {
  try {
    const res = await fetch(`${apiBase()}/api/v1/site`, {
      headers: { accept: "application/json" },
      next: { revalidate: 15 },
      signal: AbortSignal.timeout(3_000),
    });
    if (!res.ok) return DEFAULT_ICON;
    return parseIcon(((await res.json()) as { icon?: unknown }).icon);
  } catch {
    return DEFAULT_ICON;
  }
});

/** What the Admin Portal's own icon files are drawn from. */
export async function iconContext(): Promise<IconContext> {
  return {
    icon: await getIcon(),
    shareImage: null,
    siteName: "Dhabok Admin",
    tagline: "",
    apiBase: apiBase(),
  };
}

/** Changes whenever the icon does, for addresses that must not be cached stale. */
export async function iconFileVersion(): Promise<string> {
  return iconVersion(await getIcon(), null, "admin");
}

export async function brandLinks() {
  return iconLinks(await iconFileVersion());
}
