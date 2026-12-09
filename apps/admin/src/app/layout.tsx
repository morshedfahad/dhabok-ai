import type { Metadata, Viewport } from "next";
import { Noto_Sans, Noto_Sans_Bengali } from "next/font/google";
import { NextIntlClientProvider } from "next-intl";
import { getTranslations } from "next-intl/server";
import type { ReactNode } from "react";

import { AdminShell } from "@/components/shell/admin-shell";
import { getPreferences } from "@/lib/preferences";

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
  return {
    title: { default: t("title"), template: `%s · ${t("title")}` },
    robots: { index: false, follow: false },
    icons: BRAND_ICONS,
  };
}

export const viewport: Viewport = {
  width: "device-width",
  initialScale: 1,
  themeColor: [
    { media: "(prefers-color-scheme: light)", color: "#fdfcf3" },
    { media: "(prefers-color-scheme: dark)", color: "#0e1b26" },
  ],
};

export default async function RootLayout({ children }: { children: ReactNode }) {
  const prefs = await getPreferences();
  return (
    <html
      lang={prefs.locale === "bn-BD" ? "bn-BD" : "en"}
      data-theme={prefs.theme}
      className={`${notoSans.variable} ${notoBengali.variable}`}
    >
      <body>
        <NextIntlClientProvider>
          <AdminShell prefs={prefs}>{children}</AdminShell>
        </NextIntlClientProvider>
      </body>
    </html>
  );
}
