import { brandIcon } from "@dhabok/ui/brand-icons";

import { iconContext } from "@/lib/brand-assets";

/** Icon files for the tab, phones and shared links, as set in Branding. */
export async function GET(_request: Request, { params }: { params: Promise<{ name: string }> }) {
  const { name } = await params;
  return (await brandIcon(name, await iconContext())) ?? new Response(null, { status: 404 });
}
