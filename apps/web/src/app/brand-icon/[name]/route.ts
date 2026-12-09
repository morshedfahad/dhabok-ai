import { markPng, markSvgResponse } from "@dhabok/ui/brand-icons";

/** Icons for the browser tab and the phone home screen, by file name. */
const ICONS = {
  "mark.svg": () => markSvgResponse(),
  "icon-192.png": () => markPng(192),
  "icon-512.png": () => markPng(512),
  // Phones may crop these to a circle: the figure keeps to the safe centre.
  "maskable-512.png": () => markPng(512, { shape: "square", scale: 0.8 }),
} as const;

export const dynamic = "force-static";
export const dynamicParams = false;

export function generateStaticParams() {
  return Object.keys(ICONS).map((name) => ({ name }));
}

export async function GET(_request: Request, { params }: { params: Promise<{ name: string }> }) {
  const { name } = await params;
  const icon = ICONS[name as keyof typeof ICONS];
  return icon ? icon() : new Response(null, { status: 404 });
}
