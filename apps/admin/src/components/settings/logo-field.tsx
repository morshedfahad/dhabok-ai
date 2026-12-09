"use client";

import { apiCall, apiUpload } from "@dhabok/ui/api-client";
import { SURFACES } from "@dhabok/ui/brand";
import { LogoMark } from "@dhabok/ui/logo-mark";
import { Button } from "@dhabok/ui/button";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type ChangeEvent, useRef, useState } from "react";

import { adminFieldCodes } from "@/lib/field-codes";

type Variant = "light" | "dark" | "icon" | "share";

const ACCEPT: Record<Variant, string> = {
  light: "image/png,image/webp,image/svg+xml",
  dark: "image/png,image/webp,image/svg+xml",
  icon: "image/png,image/svg+xml",
  share: "image/png,image/jpeg",
};
const LABEL = {
  light: "logoLight",
  dark: "logoDark",
  icon: "appIcon",
  share: "shareImage",
} as const satisfies Record<Variant, string>;
const HINT = {
  light: "logoHint",
  dark: "logoHint",
  icon: "appIconHint",
  share: "shareImageHint",
} as const satisfies Record<Variant, string>;

/** Upload, replace or remove a brand image: a logo, the app icon or the share picture. */
export function LogoField({
  variant,
  url,
  maxBytes,
  canManage,
  icon,
}: {
  variant: Variant;
  url: string | null;
  maxBytes: number;
  canManage: boolean;
  /** Built-in icon colours, shown when nothing is uploaded. */
  icon?: { tile: string; accent: string };
}) {
  const t = useTranslations("branding");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const input = useRef<HTMLInputElement>(null);
  const [tooLarge, setTooLarge] = useState(false);
  const id = `logo-${variant}`;
  const label = t(LABEL[variant]);
  const background = variant === "dark" ? SURFACES.dark[0] : SURFACES.light[0];

  async function onFile(event: ChangeEvent<HTMLInputElement>) {
    const file = event.currentTarget.files?.[0];
    event.currentTarget.value = "";
    if (!file) return;
    setTooLarge(file.size > maxBytes);
    if (file.size > maxBytes) return;
    const ok = await form.submit(() => apiUpload("PUT", `/admin/branding/logo/${variant}`, file));
    if (ok) router.refresh();
  }

  async function remove() {
    const ok = await form.submit(() => apiCall("DELETE", `/admin/branding/logo/${variant}`));
    if (ok) router.refresh();
  }

  const error = tooLarge
    ? t("tooLarge", { kb: Math.floor(maxBytes / 1024) })
    : form.fieldError("logo");

  return (
    <div className="flex flex-col gap-3">
      <h3 className="font-medium">{label}</h3>
      <div
        className={
          variant === "share"
            ? "rounded-ui border-border grid aspect-[1200/630] max-h-48 place-items-center border p-3"
            : "rounded-ui border-border grid h-24 place-items-center border p-3"
        }
        style={{ background }}
      >
        {url ? (
          // eslint-disable-next-line @next/next/no-img-element -- the API's own image, already sized
          <img
            src={url}
            alt={t("currentLogo", { which: label })}
            className={
              variant === "share"
                ? "max-h-full max-w-full object-contain"
                : "max-h-16 max-w-full object-contain"
            }
          />
        ) : variant === "icon" && icon ? (
          <span className="flex items-center gap-3 text-sm text-[#4a5263]">
            <LogoMark className="size-14" tile={icon.tile} accent={icon.accent} />
            {t("builtInIcon")}
          </span>
        ) : variant === "share" ? (
          <span className="text-sm text-[#4a5263]">{t("builtInShare")}</span>
        ) : (
          <span
            className={variant === "light" ? "text-sm text-[#4a5263]" : "text-sm text-[#a9b1c2]"}
          >
            {t("noLogo")}
          </span>
        )}
      </div>
      <FormAlert message={form.message} error={form.error} />
      {error ? (
        <p id={`${id}-error`} role="alert" className="text-danger text-sm">
          {error}
        </p>
      ) : null}
      {canManage ? (
        <div className="flex flex-wrap gap-2">
          <input
            ref={input}
            id={id}
            type="file"
            accept={ACCEPT[variant]}
            hidden
            tabIndex={-1}
            onChange={onFile}
          />
          <Button
            variant="outline"
            disabled={form.pending}
            aria-describedby={`${id}-hint${error ? ` ${id}-error` : ""}`}
            onClick={() => input.current?.click()}
          >
            {url ? t("replace", { which: label }) : t("upload", { which: label })}
          </Button>
          {url ? (
            <Button variant="outline" disabled={form.pending} onClick={() => void remove()}>
              {t("remove", { which: label })}
            </Button>
          ) : null}
        </div>
      ) : null}
      <p id={`${id}-hint`} className="text-text-muted text-sm">
        {t(HINT[variant], { kb: Math.floor(maxBytes / 1024) })}
      </p>
    </div>
  );
}
