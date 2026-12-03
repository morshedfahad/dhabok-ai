"use server";

import { isSecureRequest } from "@dhabok/ui/secure-cookie";
import { cookies, headers } from "next/headers";

import { LOCALE_COOKIE, THEME_COOKIE, locales, themes } from "@/i18n/config";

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
  if ((locales as readonly string[]).includes(value)) await save(LOCALE_COOKIE, value);
}
