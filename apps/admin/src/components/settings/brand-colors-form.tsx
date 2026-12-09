"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { checkBrand, checkGraphic, checkSurface, ICON_FIGURE } from "@dhabok/ui/brand";
import { Button } from "@dhabok/ui/button";
import { TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { LogoMark } from "@dhabok/ui/logo-mark";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { adminFieldCodes } from "@/lib/field-codes";
import { BRAND_COLOR_KEYS, type BrandColorKey } from "@/lib/types";

type Values = Record<BrandColorKey, string>;
const HEX = /^#[0-9a-fA-F]{6}$/;
const TEXT = { light: "#14171f", dark: "#eef1f6" } as const;

/** What a field means right now: the typed colour, or the built-in one. */
const effective = (values: Values, builtIn: Values, key: BrandColorKey) => {
  const v = values[key].trim().toLowerCase();
  return v || builtIn[key];
};

/** The same checks the API makes, so problems show while typing. */
function problems(values: Values, builtIn: Values): Set<BrandColorKey> {
  const bad = new Set<BrandColorKey>();
  const e = (k: BrandColorKey) => effective(values, builtIn, k);
  const typed = (k: BrandColorKey) => values[k].trim() !== "";
  for (const k of ["background_light", "card_light"] as const) {
    if (typed(k) && !checkSurface(e(k), "light")) bad.add(k);
  }
  for (const k of ["background_dark", "card_dark"] as const) {
    if (typed(k) && !checkSurface(e(k), "dark")) bad.add(k);
  }
  const light = [e("card_light"), e("background_light")];
  const dark = [e("card_dark"), e("background_dark")];
  if (!checkBrand(e("primary_light"), "light", light)) bad.add("primary_light");
  if (!checkBrand(e("primary_dark"), "dark", dark)) bad.add("primary_dark");
  for (const k of ["icon_tile", "icon_tile_dark"] as const) {
    if (!checkGraphic(e(k), [ICON_FIGURE])) bad.add(k);
  }
  if (!checkGraphic(e("icon_accent"), [e("icon_tile"), e("icon_tile_dark")]))
    bad.add("icon_accent");
  return bad;
}

function ColorField({
  name,
  value,
  builtIn,
  onChange,
  error,
  warn,
}: {
  name: BrandColorKey;
  value: string;
  builtIn: string;
  onChange: (v: string) => void;
  error: string | undefined;
  warn: boolean;
}) {
  const t = useTranslations("branding");
  const tf = useTranslations("fieldErrors");
  const label = t(`field_${name}`);
  const trimmed = value.trim();
  return (
    <div className="flex items-end gap-3">
      <TextField
        id={name}
        label={label}
        hint={t("builtIn", { value: builtIn })}
        placeholder={builtIn}
        value={value}
        onChange={(e) => onChange(e.currentTarget.value)}
        maxLength={7}
        spellCheck={false}
        autoComplete="off"
        translate="no"
        className="font-mono"
        error={error ?? (warn ? tf(`${name}.low_contrast`) : undefined)}
      />
      <input
        type="color"
        aria-label={t("pick", { field: label })}
        value={HEX.test(trimmed) ? trimmed.toLowerCase() : builtIn}
        onChange={(e) => onChange(e.currentTarget.value)}
        className="rounded-ui border-border mb-0.5 h-11 w-14 shrink-0 cursor-pointer border bg-transparent"
      />
    </div>
  );
}

/** A small page in one theme, drawn with the colours being edited. */
function ThemePreview({
  theme,
  values,
  builtIn,
}: {
  theme: "light" | "dark";
  values: Values;
  builtIn: Values;
}) {
  const t = useTranslations("branding");
  const e = (k: BrandColorKey) => effective(values, builtIn, k);
  const primary = e(theme === "light" ? "primary_light" : "primary_dark");
  const fg =
    checkBrand(primary, theme, [])?.primaryFg ?? (theme === "light" ? "#ffffff" : "#0b1020");
  const tile = e(theme === "light" ? "icon_tile" : "icon_tile_dark");
  return (
    <div
      aria-hidden="true"
      className="rounded-ui border-border flex flex-col gap-3 border p-4"
      style={{ background: e(`background_${theme}`), color: TEXT[theme] }}
    >
      <div className="flex items-center gap-2 text-sm font-semibold">
        <LogoMark className="size-8" tile={tile} accent={e("icon_accent")} />
        {t(theme === "light" ? "previewLight" : "previewDark")}
      </div>
      <div
        className="rounded-ui flex flex-wrap items-center gap-3 p-3"
        style={{ background: e(`card_${theme}`) }}
      >
        <span className="text-sm">{t("previewCard")}</span>
        <span
          className="rounded-ui px-3 py-1.5 text-sm font-medium"
          style={{ background: primary, color: fg }}
        >
          {t("previewButton")}
        </span>
        <span className="text-sm underline" style={{ color: primary }}>
          {t("previewLink")}
        </span>
      </div>
    </div>
  );
}

const GROUPS: {
  key: "groupButtons" | "groupBackgrounds" | "groupIcon";
  fields: BrandColorKey[];
}[] = [
  { key: "groupButtons", fields: ["primary_light", "primary_dark"] },
  {
    key: "groupBackgrounds",
    fields: ["background_light", "card_light", "background_dark", "card_dark"],
  },
  { key: "groupIcon", fields: ["icon_tile", "icon_tile_dark", "icon_accent"] },
];

/** Every brand colour: buttons, backgrounds and app icon, checked together. */
export function BrandColorsForm({
  colors,
  builtIn,
  canManage,
}: {
  colors: Record<BrandColorKey, string | null>;
  builtIn: Values;
  canManage: boolean;
}) {
  const t = useTranslations("branding");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const initial = Object.fromEntries(BRAND_COLOR_KEYS.map((k) => [k, colors[k] ?? ""])) as Values;
  const [values, setValues] = useState<Values>(initial);
  const [saved, setSaved] = useState(false);
  const bad = problems(values, builtIn);
  const anySaved = BRAND_COLOR_KEYS.some((k) => colors[k]);

  async function save(next: Values) {
    setSaved(false);
    const body = Object.fromEntries(BRAND_COLOR_KEYS.map((k) => [k, next[k].trim()]));
    const ok = await form.submit(() => apiCall("PUT", "/admin/branding/colors", body));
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
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-6">
      <FormAlert message={form.message} error={form.error} />
      {saved ? <Alert tone="success">{t("saved")}</Alert> : null}
      <div className="grid gap-4 lg:grid-cols-2">
        <ThemePreview theme="light" values={values} builtIn={builtIn} />
        <ThemePreview theme="dark" values={values} builtIn={builtIn} />
      </div>
      {GROUPS.map((group) => (
        <fieldset key={group.key} disabled={!canManage} className="flex flex-col gap-3">
          <legend className="font-medium">{t(group.key)}</legend>
          <p className="text-text-muted -mt-1 text-sm">{t(`${group.key}Hint`)}</p>
          <div className="grid gap-4 md:grid-cols-2">
            {group.fields.map((name) => (
              <ColorField
                key={name}
                name={name}
                value={values[name]}
                builtIn={builtIn[name]}
                onChange={(v) => setValues((old) => ({ ...old, [name]: v }))}
                error={form.fieldError(name)}
                warn={bad.has(name)}
              />
            ))}
          </div>
        </fieldset>
      ))}
      {canManage ? (
        <div className="flex flex-wrap gap-2">
          <Button type="submit" disabled={form.pending}>
            {form.pending ? t("saving") : t("saveColors")}
          </Button>
          <Button
            variant="outline"
            disabled={form.pending || !anySaved}
            onClick={() =>
              void save(Object.fromEntries(BRAND_COLOR_KEYS.map((k) => [k, ""])) as Values)
            }
          >
            {t("resetColors")}
          </Button>
        </div>
      ) : null}
    </form>
  );
}
