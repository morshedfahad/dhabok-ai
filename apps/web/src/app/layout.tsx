import type { Metadata, Viewport } from "next";
import { Noto_Sans, Noto_Sans_Bengali } from "next/font/google";
import { NextIntlClientProvider } from "next-intl";
import { getTranslations } from "next-intl/server";
import { headers } from "next/headers";
import type { ReactNode } from "react";

import { brandCss } from "@dhabok/ui/brand";

import { RegisterServiceWorker } from "@/components/pwa/register-sw";
import { AppShell } from "@/components/shell/app-shell";
import { getPreferences } from "@/lib/preferences";
import { brandLinks } from "@/lib/brand-assets";
import { getSite } from "@/lib/site";

import "./globals.css";

const notoSans = Noto_Sans({
  subsets: ["latin"],
  variable: "--font-noto-sans",
  display: "swap",
});
const notoBengali = Noto_Sans_Bengali({
  subsets: ["bengali"],
  variable: "--font-noto-bengali",
  display: "swap",
});

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("app");
  const site = await getSite();
  const name = site.name;
  const links = await brandLinks();
  return {
    title: { default: name, template: `%s · ${name}` },
    description: t("tagline"),
    metadataBase: await siteOrigin(),
    icons: { icon: links.icon, shortcut: links.shortcut, apple: links.apple },
    openGraph: {
      siteName: name,
      title: name,
      description: t("tagline"),
      type: "website",
      images: [{ url: links.share, width: 1200, height: 630, alt: name }],
    },
    twitter: { card: "summary_large_image", images: [links.share] },
  };
}

/** The address people reached the site on, so share links are absolute. */
async function siteOrigin(): Promise<URL | undefined> {
  const h = await headers();
  const host = h.get("x-forwarded-host") ?? h.get("host");
  if (!host) return undefined;
  const local = host.startsWith("localhost") || host.startsWith("127.0.0.1");
  try {
    return new URL(`${local ? "http" : "https"}://${host}`);
  } catch {
    return undefined;
  }
}

export async function generateViewport(): Promise<Viewport> {
  const { surfaces } = await getSite();
  return {
    width: "device-width",
    initialScale: 1,
    themeColor: [
      { media: "(prefers-color-scheme: light)", color: surfaces.light.background },
      { media: "(prefers-color-scheme: dark)", color: surfaces.dark.background },
    ],
  };
}

export default async function RootLayout({ children }: { children: ReactNode }) {
  const prefs = await getPreferences();
  // Colours and backgrounds from the Admin Portal: checked as #rrggbb before use.
  const site = await getSite();
  const brand = brandCss(site.brand, site.surfaces);
  // The page's CSP nonce (src/proxy.ts); style elements need it.
  const h = await headers();
  const nonce = h.get("x-nonce") ?? undefined;
  // A chat box on a business's website: no app frame around it.
  const embed = h.get("x-embed") === "1";
  // `lang` uses the language subtag so `:lang(bn)` styles apply.
  return (
    <html
      lang={prefs.locale === "bn-BD" ? "bn-BD" : "en"}
      data-theme={prefs.theme}
      className={`${notoSans.variable} ${notoBengali.variable}`}
    >
      {brand ? (
        <head>
          <style nonce={nonce}>{brand}</style>
        </head>
      ) : null}
      <body>
        <NextIntlClientProvider>
          {embed ? children : <AppShell prefs={prefs}>{children}</AppShell>}
          {embed ? null : <RegisterServiceWorker />}
        </NextIntlClientProvider>
      </body>
    </html>
  );
}
