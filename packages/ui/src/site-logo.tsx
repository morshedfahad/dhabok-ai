import { DEFAULT_ICON, type IconBrand, type Logos } from "./brand";
import { cn } from "./cn";
import { LogoMark } from "./logo-mark";

/**
 * The site's logo, switching with the light or dark theme. Without an
 * uploaded logo: the uploaded app icon, or else the built-in Dhabok mark in
 * the icon colours chosen in the Admin Portal. Decorative: the site name is
 * always written next to it.
 */
export function SiteLogo({
  logos,
  icon = DEFAULT_ICON,
  className,
  animated = false,
}: {
  logos: Logos;
  icon?: IconBrand;
  className?: string;
  /** The built-in mark flies in and steps on hover. */
  animated?: boolean;
}) {
  const box = cn("grid size-9 shrink-0 place-items-center", className);
  if (!logos.light && !logos.dark) {
    return (
      <span aria-hidden="true" className={box}>
        {icon.image ? (
          // eslint-disable-next-line @next/next/no-img-element -- small same-origin image with its own caching
          <img src={icon.image} alt="" className="rounded-ui max-h-9 max-w-9 object-contain" />
        ) : (
          <>
            <LogoMark
              className="logo-light size-9"
              tile={icon.tile}
              accent={icon.accent}
              animated={animated}
            />
            <LogoMark
              className="logo-dark size-9"
              tile={icon.tileDark}
              accent={icon.accent}
              animated={animated}
            />
          </>
        )}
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
