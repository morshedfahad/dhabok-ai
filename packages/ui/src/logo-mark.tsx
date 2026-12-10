/**
 * The built-in Dhabok mark: a running messenger whose chat bubble forms the
 * letter d. One drawing feeds the header logo (when no logo is uploaded in
 * the Admin Portal), the browser and phone icons, and the share image.
 */

export const MARK_COLORS = {
  /** Brand blue: the tile on light backgrounds. White on it is 8.8:1. */
  tile: "#234E70",
  /** A lighter shade of the brand blue, so the tile stands out on dark backgrounds. */
  tileDark: "#3A73A0",
  /** Brand pale yellow: head and spark. */
  accent: "#FBF8BE",
} as const;

export type MarkOptions = {
  tile?: string;
  accent?: string;
  /** Rounded tile for icons the browser shows as is; square for icons the
   * phone rounds or masks itself. */
  shape?: "rounded" | "square";
  /** Share of the tile the figure fills: 1 for normal icons, 0.8 for
   * maskable icons, which phones may crop to a circle. */
  scale?: number;
};

const FIGURE = (accent: string) =>
  `<g opacity=".45"><path d="M6 45H12M8 51H14" stroke="#fff" stroke-width="3" stroke-linecap="round"/></g>` +
  `<path d="M36.5 28A9.5 9.5 0 1 0 27 37.5H17" fill="none" stroke="#fff" stroke-width="6.5" stroke-linejoin="round" stroke-linecap="round"/>` +
  `<circle cx="27" cy="28" r="3.2" fill="${accent}"/>` +
  `<path d="M43 21L36 40" stroke="#fff" stroke-width="8" stroke-linecap="round"/>` +
  `<path d="M36 40L45 46L43 54M36 40L27 52" fill="none" stroke="#fff" stroke-width="6.5" stroke-linecap="round" stroke-linejoin="round"/>` +
  `<circle cx="48" cy="11.5" r="5.5" fill="${accent}"/>`;

/** The mark as a standalone SVG document. */
export function markSvg(options: MarkOptions = {}): string {
  const {
    tile = MARK_COLORS.tile,
    accent = MARK_COLORS.accent,
    shape = "rounded",
    scale = 1,
  } = options;
  const rx = shape === "rounded" ? ' rx="15"' : "";
  const offset = Math.round(32 * (1 - scale) * 100) / 100;
  const figure =
    scale === 1
      ? FIGURE(accent)
      : `<g transform="translate(${offset} ${offset}) scale(${scale})">${FIGURE(accent)}</g>`;
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64"${rx} fill="${tile}"/>${figure}</svg>`;
}

/** The mark as a data URI, for image renderers. */
export function markDataUri(options: MarkOptions = {}): string {
  return `data:image/svg+xml;base64,${btoa(markSvg(options))}`;
}

/**
 * The mark drawn inline, sized by `className`. Decorative. `animated`: the
 * messenger flies in when it first appears and takes a quick step on hover
 * (styles in theme.css; still for people who ask for less motion).
 */
export function LogoMark({
  className,
  tile = MARK_COLORS.tile,
  accent = MARK_COLORS.accent,
  animated = false,
}: {
  className?: string;
  tile?: string;
  accent?: string;
  animated?: boolean;
}) {
  return (
    <svg
      viewBox="0 0 64 64"
      aria-hidden="true"
      focusable="false"
      className={animated ? `dhabok-mark-animated ${className ?? ""}` : className}
      overflow="hidden"
    >
      <rect className="dm-tile" width="64" height="64" rx="15" fill={tile} />
      <g className="dm-trail" opacity=".45">
        <path d="M6 45H12M8 51H14" stroke="#fff" strokeWidth="3" strokeLinecap="round" />
      </g>
      <g className="dm-run">
        <path
          d="M36.5 28A9.5 9.5 0 1 0 27 37.5H17"
          fill="none"
          stroke="#fff"
          strokeWidth="6.5"
          strokeLinejoin="round"
          strokeLinecap="round"
        />
        <circle className="dm-spark" cx="27" cy="28" r="3.2" fill={accent} />
        <path d="M43 21L36 40" stroke="#fff" strokeWidth="8" strokeLinecap="round" />
        <path
          d="M36 40L45 46L43 54M36 40L27 52"
          fill="none"
          stroke="#fff"
          strokeWidth="6.5"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
        <circle cx="48" cy="11.5" r="5.5" fill={accent} />
      </g>
    </svg>
  );
}
