"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { type BrandColor, checkBrand, SURFACES } from "@dhabok/ui/brand";
import { Button } from "@dhabok/ui/button";
import { TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { adminFieldCodes } from "@/lib/field-codes";

type Theme = "light" | "dark";

/** The built-in colours (packages/ui/src/theme.css). */
const BUILT_IN: Record<Theme, BrandColor> = {
  light: { primary: "#1f5fd1", primaryFg: "#ffffff" },
  dark: { primary: "#7aa7ff", primaryFg: "#0b1020" },
};
const TEXT: Record<Theme, string> = { light: "#14171f", dark: "#eef1f6" };

/** How a brand colour looks on the theme's card background. */
function Preview({ theme, color }: { theme: Theme; color: BrandColor }) {
  const t = useTranslations("branding");
  return (
    <div
      aria-hidden="true"
      className="rounded-ui border-border flex flex-wrap items-center gap-3 border p-4"
      style={{ background: SURFACES[theme][0], color: TEXT[theme] }}
    >
      <span
        className="rounded-ui px-4 py-2 text-sm font-medium"
        style={{ background: color.primary, color: color.primaryFg }}
      >
        {t("previewButton")}
      </span>
      <span className="text-sm underline" style={{ color: color.primary }}>
        {t("previewLink")}
      </span>
    </div>
  );
}

function ColorField({
  theme,
  value,
  onChange,
  error,
}: {
  theme: Theme;
  value: string;
  onChange: (v: string) => void;
  error: string | undefined;
}) {
  const t = useTranslations("branding");
  const id = `primary_${theme}`;
  const trimmed = value.trim();
  const checked = trimmed ? checkBrand(trimmed, theme) : BUILT_IN[theme];
  const pickerValue = /^#[0-9a-fA-F]{6}$/.test(trimmed)
    ? trimmed.toLowerCase()
    : BUILT_IN[theme].primary;
  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-end gap-3">
        <TextField
          id={id}
          label={t(theme === "light" ? "colorLight" : "colorDark")}
          hint={t("colorHint")}
          placeholder={BUILT_IN[theme].primary}
          value={value}
          onChange={(e) => onChange(e.currentTarget.value)}
          maxLength={7}
          spellCheck={false}
          autoComplete="off"
          translate="no"
          className="font-mono"
          error={error}
        />
        <input
          type="color"
          aria-label={t(theme === "light" ? "pickLight" : "pickDark")}
          value={pickerValue}
          onChange={(e) => onChange(e.currentTarget.value)}
          className="rounded-ui border-border mb-0.5 h-11 w-14 shrink-0 cursor-pointer border bg-transparent"
        />
      </div>
      {checked ? (
        <Preview theme={theme} color={checked} />
      ) : (
        <p role="status" className="text-danger text-sm">
          {t("lowContrast")}
        </p>
      )}
    </div>
  );
}

/** Brand colours for light and dark mode, checked for readability. */
export function BrandColorsForm({
  light,
  dark,
  canManage,
}: {
  light: string | null;
  dark: string | null;
  canManage: boolean;
}) {
  const t = useTranslations("branding");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const [values, setValues] = useState<Record<Theme, string>>({
    light: light ?? "",
    dark: dark ?? "",
  });
  const [saved, setSaved] = useState(false);

  async function save(next: Record<Theme, string>) {
    setSaved(false);
    const ok = await form.submit(() =>
      apiCall("PUT", "/admin/branding/colors", {
        primary_light: next.light.trim(),
        primary_dark: next.dark.trim(),
      }),
    );
    if (ok) {
      setValues(next);
      setSaved(true);
      router.refresh();
    }
  }

  function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    void save(values);
  }

  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      {saved ? <Alert tone="success">{t("saved")}</Alert> : null}
      <fieldset disabled={!canManage} className="grid gap-6 lg:grid-cols-2">
        <legend className="sr-only">{t("colors")}</legend>
        {(["light", "dark"] as const).map((theme) => (
          <ColorField
            key={theme}
            theme={theme}
            value={values[theme]}
            onChange={(v) => setValues((old) => ({ ...old, [theme]: v }))}
            error={form.fieldError(`primary_${theme}`)}
          />
        ))}
      </fieldset>
      {canManage ? (
        <div className="flex flex-wrap gap-2">
          <Button type="submit" disabled={form.pending}>
            {form.pending ? t("saving") : t("saveColors")}
          </Button>
          <Button
            variant="outline"
            disabled={form.pending || (!light && !dark)}
            onClick={() => void save({ light: "", dark: "" })}
          >
            {t("resetColors")}
          </Button>
        </div>
      ) : null}
    </form>
  );
}
