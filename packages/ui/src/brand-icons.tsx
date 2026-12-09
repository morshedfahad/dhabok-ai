import { ImageResponse } from "next/og";

import { MARK_COLORS, markDataUri, markSvg, type MarkOptions } from "./logo-mark";

/**
 * Icon files built from the Dhabok mark, for each app's metadata routes:
 * the browser tab icon, the phone home-screen icons and the share image.
 * Rendered as PNG on request and cached like other static files.
 */

/** The mark as a square PNG of `size` pixels. */
export function markPng(size: number, options: MarkOptions = {}): ImageResponse {
  return new ImageResponse(
    // eslint-disable-next-line @next/next/no-img-element -- rendered to PNG, not a page
    <img src={markDataUri(options)} width={size} height={size} alt="" />,
    { width: size, height: size, headers: { "Cache-Control": CACHE } },
  );
}

/** The mark as SVG, the sharpest tab icon for browsers that take it. */
export function markSvgResponse(): Response {
  return new Response(markSvg(), {
    headers: { "Content-Type": "image/svg+xml", "Cache-Control": CACHE },
  });
}

/** The image shown when a link to the site is shared: mark, name, tagline. */
export function shareImage(name: string, tagline: string): ImageResponse {
  return new ImageResponse(
    <div
      style={{
        width: "100%",
        height: "100%",
        display: "flex",
        alignItems: "center",
        gap: 64,
        padding: "0 96px",
        background: MARK_COLORS.tile,
        color: "#ffffff",
      }}
    >
      {/* eslint-disable-next-line @next/next/no-img-element -- rendered to PNG, not a page */}
      <img
        src={markDataUri({ tile: "#0B6577" })}
        width={260}
        height={260}
        alt=""
        style={{ borderRadius: 60 }}
      />
      <div style={{ display: "flex", flexDirection: "column", gap: 20 }}>
        <div style={{ fontSize: 96, fontWeight: 700, letterSpacing: -2 }}>{name}</div>
        <div style={{ fontSize: 44, color: MARK_COLORS.accent }}>{tagline}</div>
      </div>
    </div>,
    { width: SHARE_SIZE.width, height: SHARE_SIZE.height },
  );
}

export const SHARE_SIZE = { width: 1200, height: 630 } as const;

const CACHE = "public, max-age=86400, stale-while-revalidate=604800";
