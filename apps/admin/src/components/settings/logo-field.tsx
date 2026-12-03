"use client";

import { apiCall, apiUpload } from "@dhabok/ui/api-client";
import { SURFACES } from "@dhabok/ui/brand";
import { Button } from "@dhabok/ui/button";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type ChangeEvent, useRef, useState } from "react";

import { adminFieldCodes } from "@/lib/field-codes";

const ACCEPT = "image/png,image/webp,image/svg+xml";

/** Upload, replace or remove the logo for light or dark backgrounds. */
export function LogoField({
  variant,
  url,
  maxBytes,
  canManage,
}: {
  variant: "light" | "dark";
  url: string | null;
  maxBytes: number;
  canManage: boolean;
}) {
  const t = useTranslations("branding");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const input = useRef<HTMLInputElement>(null);
  const [tooLarge, setTooLarge] = useState(false);
  const id = `logo-${variant}`;
  const label = t(variant === "light" ? "logoLight" : "logoDark");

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
        className="rounded-ui border-border grid h-24 place-items-center border p-3"
        style={{ background: SURFACES[variant][0] }}
      >
        {url ? (
          // eslint-disable-next-line @next/next/no-img-element -- the API's own image, already sized
          <img
            src={url}
            alt={t("currentLogo", { which: label })}
            className="max-h-16 max-w-full object-contain"
          />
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
            accept={ACCEPT}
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
        {t("logoHint", { kb: Math.floor(maxBytes / 1024) })}
      </p>
    </div>
  );
}
