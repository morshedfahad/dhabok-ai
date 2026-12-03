"use client";

import { TextAreaField, TextField } from "@dhabok/ui/field";
import { useTranslations } from "next-intl";

import type { LanguageView, Localized } from "@/lib/types";

/** One text field per language, named `<prefix>-<code>`. */
export function LocalizedFields({
  prefix,
  label,
  languages,
  value,
  error,
  multiline = false,
  required = false,
  maxLength,
}: {
  prefix: string;
  label: string;
  languages: LanguageView[];
  value: Localized;
  /** Shown on the default language's field. */
  error?: string | undefined;
  multiline?: boolean;
  /** The default language's text is required. */
  required?: boolean;
  maxLength: number;
}) {
  const t = useTranslations("modules");
  return (
    <fieldset className="flex flex-col gap-3">
      <legend className="mb-1 text-sm font-semibold">{label}</legend>
      {languages.map((l) => {
        const props = {
          id: `${prefix}-${l.code}`,
          label: `${l.english_name}${required && l.is_default ? ` (${t("required")})` : ""}`,
          defaultValue: value[l.code] ?? "",
          maxLength,
          lang: l.code,
          error: l.is_default ? error : undefined,
          hint: l.is_default ? undefined : t("fallbackHint"),
          required: required && l.is_default,
        };
        return multiline ? (
          <TextAreaField key={l.code} {...props} />
        ) : (
          <TextField key={l.code} {...props} />
        );
      })}
    </fieldset>
  );
}

/** Reads the fields LocalizedFields made back into `{ code: text }`. */
export function readLocalized(
  data: FormData,
  prefix: string,
  languages: LanguageView[],
): Localized {
  const out: Localized = {};
  for (const l of languages) {
    const v = data.get(`${prefix}-${l.code}`);
    if (typeof v === "string" && v.trim()) out[l.code] = v.trim();
  }
  return out;
}
