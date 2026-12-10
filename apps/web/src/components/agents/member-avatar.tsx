import { cn } from "@dhabok/ui/cn";

/** Up to two letters from a name (first letters of the first two words). */
export function initials(name: string): string {
  const words = name.trim().split(/\s+/u).filter(Boolean);
  const letters = words.slice(0, 2).map((w) => Array.from(w)[0] ?? "");
  return letters.join("").toLocaleUpperCase() || "?";
}

/** A stable hue (0–359) for an id, so each member keeps its colour. */
export function hueFor(id: string): number {
  let h = 0;
  for (const ch of id) h = (h * 31 + (ch.codePointAt(0) ?? 0)) % 360;
  return h;
}

/** An AI team member's face: initials on a colour of its own. Decorative. */
export function MemberAvatar({
  id,
  name,
  size = "md",
}: {
  id: string;
  name: string;
  size?: "sm" | "md" | "lg";
}) {
  return (
    <span
      aria-hidden="true"
      // Dark enough for white text in light and dark themes (contrast ≥ 4.5:1).
      style={{ backgroundColor: `hsl(${hueFor(id)} 55% 28%)` }}
      className={cn(
        "inline-grid shrink-0 place-items-center rounded-full font-semibold text-white select-none",
        size === "sm" && "size-6 text-[0.625rem]",
        size === "md" && "size-9 text-sm",
        size === "lg" && "size-14 text-lg",
      )}
    >
      {initials(name)}
    </span>
  );
}
