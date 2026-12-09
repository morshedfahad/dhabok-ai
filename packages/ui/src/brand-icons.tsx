import { ImageResponse } from "next/og";

import type { IconBrand } from "./brand";
import { markDataUri, markSvg } from "./logo-mark";

/**
 * Every icon file the browser, phones and other sites ask for, made from the
 * branding in the Admin Portal: the uploaded app icon if there is one, else
 * the built-in Dhabok mark in the chosen icon colours; the uploaded share
 * image, else one drawn from the icon, the site name and tagline.
 *
 * Addresses carry a version (see `iconVersion`), so files can be cached for
 * an hour and still change as soon as staff change the branding.
 */

export const ICON_FILES = [
  "mark.svg",
  "favicon-48.png",
  "apple-180.png",
  "icon-192.png",
  "icon-512.png",
  "maskable-512.png",
  "share.png",
] as const;
export type IconFile = (typeof ICON_FILES)[number];

export const SHARE_SIZE = { width: 1200, height: 630 } as const;

export interface IconContext {
  icon: IconBrand;
  shareImage: string | null;
  siteName: string;
  tagline: string;
  /** Where the API answers, for uploaded images. */
  apiBase: string;
}

const CACHE = "public, max-age=3600, stale-while-revalidate=86400";
// Uploaded SVGs are checked on upload; this stops one running anything if opened directly.
const SANDBOX = "default-src 'none'; style-src 'unsafe-inline'; sandbox";

interface Asset {
  type: string;
  bytes: ArrayBuffer;
}

async function load(apiBase: string, path: string | null): Promise<Asset | null> {
  if (!path) return null;
  try {
    const res = await fetch(`${apiBase}${path}`, { signal: AbortSignal.timeout(3_000) });
    if (!res.ok) return null;
    const type = (res.headers.get("content-type") ?? "").split(";")[0]?.trim() ?? "";
    return { type, bytes: await res.arrayBuffer() };
  } catch {
    return null;
  }
}

const dataUri = (a: Asset) => `data:${a.type};base64,${Buffer.from(a.bytes).toString("base64")}`;

/** `hex` moved `amount` (0 to 1) towards black. */
export function darken(hex: string, amount: number): string {
  const n = Number.parseInt(hex.slice(1), 16);
  const ch = (shift: number) =>
    Math.round(((n >> shift) & 255) * (1 - amount))
      .toString(16)
      .padStart(2, "0");
  return `#${ch(16)}${ch(8)}${ch(0)}`;
}

/** A square PNG: `src` on a tile of the icon colour, filling `scale` of it. */
function png(src: string, size: number, tile: string, scale = 1): ImageResponse {
  const inner = Math.round(size * scale);
  return new ImageResponse(
    <div
      style={{
        width: "100%",
        height: "100%",
        display: "flex",
        alignItems: "center",
        justifyContent: "center",
        background: scale === 1 ? "transparent" : tile,
      }}
    >
      {/* eslint-disable-next-line @next/next/no-img-element -- rendered to PNG, not a page */}
      <img src={src} width={inner} height={inner} alt="" />
    </div>,
    { width: size, height: size, headers: { "Cache-Control": CACHE } },
  );
}

function share(ctx: IconContext, src: string): ImageResponse {
  return new ImageResponse(
    <div
      style={{
        width: "100%",
        height: "100%",
        display: "flex",
        alignItems: "center",
        gap: 64,
        padding: "0 96px",
        background: ctx.icon.tile,
        color: "#ffffff",
      }}
    >
      {/* eslint-disable-next-line @next/next/no-img-element -- rendered to PNG, not a page */}
      <img src={src} width={260} height={260} alt="" style={{ borderRadius: 60 }} />
      <div style={{ display: "flex", flexDirection: "column", gap: 20, maxWidth: 680 }}>
        <div style={{ fontSize: 96, fontWeight: 700, letterSpacing: -2 }}>{ctx.siteName}</div>
        <div style={{ fontSize: 44, color: ctx.icon.accent }}>{ctx.tagline}</div>
      </div>
    </div>,
    { ...SHARE_SIZE, headers: { "Cache-Control": CACHE } },
  );
}

/** One icon file, or `null` for an unknown name. */
export async function brandIcon(name: string, ctx: IconContext): Promise<Response | null> {
  if (!(ICON_FILES as readonly string[]).includes(name)) return null;
  const file = name as IconFile;
  const { icon } = ctx;
  const uploaded = await load(ctx.apiBase, icon.image);
  const colors = { tile: icon.tile, accent: icon.accent };

  if (file === "share.png") {
    const own = await load(ctx.apiBase, ctx.shareImage);
    if (own) {
      return new Response(own.bytes, {
        headers: { "Content-Type": own.type, "Cache-Control": CACHE },
      });
    }
    return share(
      ctx,
      uploaded ? dataUri(uploaded) : markDataUri({ ...colors, tile: darken(icon.tile, 0.25) }),
    );
  }

  if (file === "mark.svg") {
    let body: string | ArrayBuffer = markSvg(colors);
    if (uploaded?.type === "image/svg+xml") body = uploaded.bytes;
    else if (uploaded) {
      body = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><image href="${dataUri(uploaded)}" width="64" height="64"/></svg>`;
    }
    return new Response(body, {
      headers: {
        "Content-Type": "image/svg+xml",
        "Cache-Control": CACHE,
        "Content-Security-Policy": SANDBOX,
      },
    });
  }

  const own = uploaded ? dataUri(uploaded) : null;
  switch (file) {
    case "favicon-48.png":
      return png(own ?? markDataUri(colors), 48, icon.tile);
    case "apple-180.png":
      // iPhone and iPad round the corners themselves.
      return png(own ?? markDataUri({ ...colors, shape: "square" }), 180, icon.tile);
    case "icon-192.png":
      return png(own ?? markDataUri(colors), 192, icon.tile);
    case "icon-512.png":
      return png(own ?? markDataUri(colors), 512, icon.tile);
    case "maskable-512.png":
      // Phones may crop these to a circle: the picture keeps to the safe centre.
      return own
        ? png(own, 512, icon.tile, 0.8)
        : png(markDataUri({ ...colors, shape: "square", scale: 0.8 }), 512, icon.tile);
  }
}

/** Page metadata links to the icons, versioned so changes show at once. */
export function iconLinks(version: string) {
  const at = (file: IconFile) => `/brand-icon/${file}?v=${version}`;
  return {
    icon: [
      { url: at("mark.svg"), type: "image/svg+xml" },
      { url: at("favicon-48.png"), sizes: "48x48", type: "image/png" },
    ],
    shortcut: [{ url: `/favicon.ico?v=${version}` }],
    apple: [{ url: at("apple-180.png"), sizes: "180x180", type: "image/png" }],
    share: at("share.png"),
    manifest: [
      { src: at("icon-192.png"), sizes: "192x192", type: "image/png", purpose: "any" as const },
      { src: at("icon-512.png"), sizes: "512x512", type: "image/png", purpose: "any" as const },
      {
        src: at("maskable-512.png"),
        sizes: "512x512",
        type: "image/png",
        purpose: "maskable" as const,
      },
    ],
  };
}
