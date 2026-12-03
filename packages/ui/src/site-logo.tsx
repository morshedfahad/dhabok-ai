import type { Logos } from "./brand";
import { cn } from "./cn";

/**
 * The site's logo, switching with the light or dark theme; the first letter
 * of the site name when there is none. Decorative: the site name is always
 * written next to it.
 */
export function SiteLogo({
  logos,
  siteName,
  className,
}: {
  logos: Logos;
  siteName: string;
  className?: string;
}) {
  const box = cn("grid size-9 shrink-0 place-items-center", className);
  if (!logos.light && !logos.dark) {
    return (
      <span
        aria-hidden="true"
        className={cn(box, "rounded-ui bg-primary text-primary-fg text-sm font-bold")}
      >
        {siteName.trim().charAt(0).toUpperCase() || "D"}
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
