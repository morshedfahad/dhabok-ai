import { markPng } from "@dhabok/ui/brand-icons";

// Older browsers and crawlers ask for /favicon.ico; a PNG answers them all.
export const dynamic = "force-static";

export function GET() {
  return markPng(48);
}
