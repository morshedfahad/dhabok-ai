"use client";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";

import type { LanguageView } from "@/lib/types";

/** Turn a language on or off, or make it the default. */
export function LanguageActions({ language }: { language: LanguageView }) {
  const t = useTranslations("languages");
  const router = useRouter();
  const form = useApiForm();

  async function change(enabled: boolean, makeDefault: boolean) {
    const ok = await form.submit(() =>
      apiCall("PUT", `/admin/languages/${encodeURIComponent(language.code)}`, {
        enabled,
        default: makeDefault,
      }),
    );
    if (ok) router.refresh();
  }

  if (language.is_default) {
    return <p className="text-text-muted text-sm">{t("defaultLocked")}</p>;
  }
  return (
    <div className="flex flex-col items-start gap-2">
      <FormAlert message={form.message} error={form.error} />
      <div className="flex flex-wrap gap-2">
        {language.enabled ? (
          <Button
            variant="outline"
            size="sm"
            disabled={form.pending}
            onClick={() => change(false, false)}
            aria-label={t("turnOffLabel", { name: language.english_name })}
          >
            {t("turnOff")}
          </Button>
        ) : (
          <Button
            variant="outline"
            size="sm"
            disabled={form.pending}
            onClick={() => change(true, false)}
            aria-label={t("turnOnLabel", { name: language.english_name })}
          >
            {t("turnOn")}
          </Button>
        )}
        <Button
          variant="outline"
          size="sm"
          disabled={form.pending}
          onClick={() => change(true, true)}
          aria-label={t("makeDefaultLabel", { name: language.english_name })}
        >
          {t("makeDefault")}
        </Button>
      </div>
    </div>
  );
}
