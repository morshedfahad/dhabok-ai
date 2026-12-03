"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { adminFieldCodes } from "@/lib/field-codes";
import type { AdminModuleView, LanguageView } from "@/lib/types";

import { LocalizedFields, readLocalized } from "./localized-fields";

/** Edit a module's names, description, order and on/off switch. */
export function ModuleForm({
  module,
  languages,
}: {
  module: AdminModuleView;
  languages: LanguageView[];
}) {
  const t = useTranslations("modules");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const [saved, setSaved] = useState(false);
  const p = module.key;

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const data = new FormData(event.currentTarget);
    const ok = await form.submit(() =>
      apiCall("PUT", `/admin/modules/${encodeURIComponent(module.key)}`, {
        name: readLocalized(data, `${p}-name`, languages),
        description: readLocalized(data, `${p}-description`, languages),
        available: data.get(`${p}-available`) === "on",
        sort_order: Number(data.get(`${p}-sort`) ?? 0) || 0,
      }),
    );
    if (ok) {
      setSaved(true);
      router.refresh();
    }
  }

  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      {saved ? <Alert tone="success">{t("saved")}</Alert> : null}
      <LocalizedFields
        prefix={`${p}-name`}
        label={t("name")}
        languages={languages}
        value={module.name}
        error={form.fieldError("name")}
        required
        maxLength={80}
      />
      <LocalizedFields
        prefix={`${p}-description`}
        label={t("description")}
        languages={languages}
        value={module.description}
        error={form.fieldError("description")}
        multiline
        maxLength={400}
      />
      <TextField
        id={`${p}-sort`}
        type="number"
        inputMode="numeric"
        label={t("order")}
        hint={t("orderHint")}
        defaultValue={module.sort_order}
        className="max-w-32"
      />
      <label className="flex items-start gap-3">
        <input
          type="checkbox"
          name={`${p}-available`}
          defaultChecked={module.available}
          className="mt-1 size-4 accent-[var(--color-primary)]"
        />
        <span className="flex flex-col">
          <span className="font-medium">{t("available")}</span>
          <span className="text-text-muted text-sm">{t("availableHint")}</span>
        </span>
      </label>
      <div>
        <Button type="submit" disabled={form.pending}>
          {form.pending ? t("saving") : t("save")}
        </Button>
      </div>
    </form>
  );
}
