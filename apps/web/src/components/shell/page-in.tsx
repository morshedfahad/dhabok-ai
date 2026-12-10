"use client";

import { usePathname } from "next/navigation";
import type { ReactNode } from "react";

/** Each page eases in when opened (still for people who ask for less motion). */
export function PageIn({ children }: { children: ReactNode }) {
  const pathname = usePathname();
  return (
    <div key={pathname} className="page-in">
      {children}
    </div>
  );
}
