import { ICON_FILES } from "@dhabok/ui/brand-icons";
import { getTranslations } from "next-intl/server";

const SIZES: Record<(typeof ICON_FILES)[number], string> = {
  "mark.svg": "SVG",
  "favicon-48.png": "48 × 48",
  "apple-180.png": "180 × 180",
  "icon-192.png": "192 × 192",
  "icon-512.png": "512 × 512",
  "maskable-512.png": "512 × 512",
  "share.png": "1200 × 630",
};

/**
 * The icon files as browsers and phones receive them. Drawn by this portal
 * from the same branding as the customer site; the share picture is opened
 * on the customer site, where it carries the site name and tagline.
 */
export async function IconFiles({ siteUrl, version }: { siteUrl: string; version: string }) {
  const t = await getTranslations("branding");
  const stamp = version;
  const base = /^https?:\/\/[^\s/]+$/.test(siteUrl.replace(/\/$/, ""))
    ? siteUrl.replace(/\/$/, "")
    : "";
  return (
    <ul className="grid grid-cols-2 gap-4 sm:grid-cols-3 lg:grid-cols-6">
      {ICON_FILES.filter((f) => f !== "share.png").map((file) => (
        <li key={file} className="flex flex-col items-center gap-2 text-center">
          <a
            href={`/brand-icon/${file}?v=${stamp}`}
            target="_blank"
            rel="noopener"
            className="rounded-ui border-border grid size-24 place-items-center border bg-[#f6f3e4] p-2"
          >
            {/* eslint-disable-next-line @next/next/no-img-element -- this portal's own icon file */}
            <img
              src={`/brand-icon/${file}?v=${stamp}`}
              alt={file}
              className="max-h-full max-w-full"
            />
          </a>
          <span className="font-mono text-xs" translate="no">
            {file}
          </span>
          <span className="text-text-muted text-xs">{SIZES[file]}</span>
        </li>
      ))}
      {base ? (
        <li className="flex flex-col items-center justify-center gap-2 text-center">
          <a
            href={`${base}/brand-icon/share.png?v=${stamp}`}
            target="_blank"
            rel="noopener"
            className="text-primary text-sm underline"
          >
            {t("shareImage")}
          </a>
          <span className="text-text-muted text-xs">{SIZES["share.png"]}</span>
        </li>
      ) : null}
    </ul>
  );
}
