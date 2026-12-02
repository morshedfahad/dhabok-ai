import type { ReactNode } from "react";

import { cn } from "@/lib/cn";

/**
 * A container that scrolls sideways on narrow screens (for wide tables).
 * It is focusable so keyboard users can scroll it with the arrow keys
 * (WCAG 2.1.1, axe `scrollable-region-focusable`), and it is a named region
 * so screen readers announce what it holds.
 */
export function ScrollRegion({
  labelledBy,
  children,
  className,
}: {
  labelledBy: string;
  children: ReactNode;
  className?: string;
}) {
  return (
    <div
      role="region"
      aria-labelledby={labelledBy}
      tabIndex={0}
      className={cn(
        "rounded-ui border-border bg-surface overflow-x-auto border focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-[var(--focus)]",
        className,
      )}
    >
      {children}
    </div>
  );
}
