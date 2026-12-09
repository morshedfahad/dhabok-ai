import type { Metadata, Viewport } from "next";
import { Noto_Sans, Noto_Sans_Bengali } from "next/font/google";
import { NextIntlClientProvider } from "next-intl";
import { getTranslations } from "next-intl/server";
import { headers } from "next/headers";
import type { ReactNode } from "react";

import { brandCss } from "@dhabok/ui/brand";

import { AppShell } from "@/components/shell/app-shell";
import { getPreferences } from "@/lib/preferences";
import { getSite } from "@/lib/site";

import "./globals.css";

/** Tab and iPhone icons from the Dhabok mark (see apple-icon.tsx). */
const BRAND_ICONS = {
  icon: [
    { url: "/brand-icon/mark.svg", type: "image/svg+xml" },
    { url: "/favicon.ico", sizes: "48x48" },
  ],
  apple: [{ url: "/apple-icon", sizes: "180x180", type: "image/png" }],
};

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
  const name = (await getSite()).name;
  return {
    title: { default: name, template: `%s · ${name}` },
    description: t("tagline"),
    metadataBase: await siteOrigin(),
    icons: BRAND_ICONS,
    openGraph: { siteName: name, title: name, description: t("tagline"), type: "website" },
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

export const viewport: Viewport = {
  width: "device-width",
  initialScale: 1,
  themeColor: [
    { media: "(prefers-color-scheme: light)", color: "#f7f8fa" },
    { media: "(prefers-color-scheme: dark)", color: "#0f1218" },
  ],
};

export default async function RootLayout({ children }: { children: ReactNode }) {
  const prefs = await getPreferences();
  // Brand colours from the Admin Portal: checked as #rrggbb before use.
  const brand = brandCss((await getSite()).brand);
  // The page's CSP nonce (src/proxy.ts); style elements need it.
  const nonce = (await headers()).get("x-nonce") ?? undefined;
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
          <AppShell prefs={prefs}>{children}</AppShell>
        </NextIntlClientProvider>
      </body>
    </html>
  );
}
