import { cn } from "@dhabok/ui/cn";

const LOOK: Record<string, { letter: string; className: string }> = {
  facebook: { letter: "f", className: "bg-[#1877F2] text-white" },
  instagram: {
    letter: "IG",
    className: "bg-[linear-gradient(45deg,#F58529,#DD2A7B,#8134AF)] text-white",
  },
  whatsapp: { letter: "W", className: "bg-[#075E54] text-white" },
  web: { letter: "www", className: "bg-primary text-primary-fg text-[0.45rem]" },
  linkedin: { letter: "in", className: "bg-[#0A66C2] text-white" },
  x: { letter: "X", className: "bg-black text-white dark:bg-white dark:text-black" },
  youtube: { letter: "▶", className: "bg-[#CC0000] text-white" },
  tiktok: { letter: "♪", className: "bg-black text-white" },
};

/** A small badge for a platform; decorative (the name is always written). */
export function PlatformIcon({ platform, className }: { platform: string; className?: string }) {
  const look = LOOK[platform] ?? { letter: "•", className: "bg-surface-muted text-text" };
  return (
    <span
      aria-hidden="true"
      className={cn(
        "inline-grid size-5 shrink-0 place-items-center rounded-[5px] text-[0.6rem] leading-none font-bold",
        look.className,
        className,
      )}
    >
      {look.letter}
    </span>
  );
}
