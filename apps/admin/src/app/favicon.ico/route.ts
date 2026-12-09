import { brandIcon } from "@dhabok/ui/brand-icons";

import { iconContext } from "@/lib/site-brand";

// Older browsers and crawlers ask for /favicon.ico; a PNG answers them all.
export async function GET() {
  return (
    (await brandIcon("favicon-48.png", await iconContext())) ?? new Response(null, { status: 404 })
  );
}
