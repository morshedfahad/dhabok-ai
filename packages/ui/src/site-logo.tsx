import type { Logos } from "./brand";
import { cn } from "./cn";
import { LogoMark, MARK_COLORS } from "./logo-mark";

/**
 * The site's logo, switching with the light or dark theme; the built-in
 * Dhabok mark when none is uploaded in the Admin Portal. Decorative: the site name is always
 * written next to it.
 */
export function SiteLogo({
  logos,
  className,
}: {
  logos: Logos;
  /** Written next to the logo by the caller; kept for compatibility. */
  siteName?: string;
  className?: string;
}) {
  const box = cn("grid size-9 shrink-0 place-items-center", className);
  if (!logos.light && !logos.dark) {
    return (
      <span aria-hidden="true" className={box}>
        <LogoMark className="logo-light size-9" />
        <LogoMark className="logo-dark size-9" tile={MARK_COLORS.tileDark} />
      </span>
    );
  }
  const light = logos.light ?? logos.dark;
  const dark = logos.dark ?? logos.light;
  return (
    <span aria-hidden="true" className={box}>
      {/* eslint-disable-next-line @next/next/no-img-element -- small same-origin image with its own caching */}
      <img src={light ?? ""} alt="" className="logo-light max-h-9 max-w-9 object-contain" />
      {/* eslint-disable-next-line @next/next/no-img-element -- as above */}
      <img src={dark ?? ""} alt="" className="logo-dark max-h-9 max-w-9 object-contain" />
    </span>
  );
}
