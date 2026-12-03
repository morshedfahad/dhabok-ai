"use server";

import { cookies, headers } from "next/headers";

import { LOCALE_COOKIE, SIDEBAR_COOKIE, THEME_COOKIE, sidebarStates, themes } from "@/i18n/config";
import { getSite } from "@/lib/site";
import { isSecureRequest } from "@dhabok/ui/secure-cookie";

const ONE_YEAR = 60 * 60 * 24 * 365;

/** Display preferences only. Nothing here is security-sensitive. */
async function save(name: string, value: string): Promise<void> {
  const store = await cookies();
  const secure = isSecureRequest((await headers()).get("x-forwarded-proto"));
  store.set(name, value, {
    path: "/",
    maxAge: ONE_YEAR,
    sameSite: "lax",
    httpOnly: true,
    secure,
  });
}

function read(formData: FormData, key: string): string {
  const value = formData.get(key);
  return typeof value === "string" ? value : "";
}

export async function setTheme(formData: FormData): Promise<void> {
  const value = read(formData, "theme");
  if ((themes as readonly string[]).includes(value)) await save(THEME_COOKIE, value);
}

export async function setLocale(formData: FormData): Promise<void> {
  const value = read(formData, "locale");
  // Only languages staff have turned on (and this app ships).
  if ((await getSite()).languages.some((l) => l.code === value)) await save(LOCALE_COOKIE, value);
}

export async function setSidebar(formData: FormData): Promise<void> {
  const value = read(formData, "sidebar");
  if ((sidebarStates as readonly string[]).includes(value)) await save(SIDEBAR_COOKIE, value);
}
