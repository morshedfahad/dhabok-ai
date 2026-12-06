"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { SelectField, TextAreaField, TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { LocalizedFields, readLocalized } from "@/components/modules/localized-fields";
import { adminFieldCodes } from "@/lib/field-codes";
import type { AgentTemplateView, LanguageView, ModelView } from "@/lib/types";

/** Add an agent template, or change one. */
export function TemplateForm({
  template,
  languages,
  models,
}: {
  template?: AgentTemplateView;
  languages: LanguageView[];
  models: ModelView[];
}) {
  const t = useTranslations("agentTemplates");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const [saved, setSaved] = useState(false);
  const p = template ? `tpl-${template.id}` : "tpl-new";
  const usable = models.filter((m) => m.enabled && m.kind !== "embedding");
  const fallback = usable.find((m) => m.is_default && m.provider_enabled);

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const element = event.currentTarget;
    const data = new FormData(element);
    const model = data.get(`${p}-model`);
    const body = {
      name: readLocalized(data, `${p}-name`, languages),
      description: readLocalized(data, `${p}-description`, languages),
      instructions: String(data.get(`${p}-instructions`) ?? "").trim(),
      model_id: typeof model === "string" && model ? model : null,
      published: data.get(`${p}-published`) === "on",
      sort_order: Number(data.get(`${p}-sort`) ?? 0) || 0,
    };
    const ok = await form.submit(() =>
      template
        ? apiCall("PUT", `/admin/ai/agent-templates/${template.id}`, body)
        : apiCall("POST", "/admin/ai/agent-templates", body),
    );
    if (ok) {
      setSaved(true);
      if (!template) element.reset();
      router.refresh();
    }
  }

  return (
    <form onSubmit={onSubmit} noValidate className="flex max-w-2xl flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      {saved ? <Alert tone="success">{t("saved")}</Alert> : null}
      <LocalizedFields
        prefix={`${p}-name`}
        label={t("name")}
        languages={languages}
        value={template?.name ?? {}}
        error={form.fieldError("name")}
        required
        maxLength={80}
      />
      <LocalizedFields
        prefix={`${p}-description`}
        label={t("description")}
        languages={languages}
        value={template?.description ?? {}}
        error={form.fieldError("description")}
        maxLength={400}
      />
      <TextAreaField
        id={`${p}-instructions`}
        label={t("instructions")}
        hint={t("instructionsHint")}
        rows={8}
        maxLength={20000}
        required
        defaultValue={template?.instructions ?? ""}
        error={form.fieldError("instructions")}
      />
      <SelectField
        id={`${p}-model`}
        label={t("model")}
        hint={t("modelHint")}
        defaultValue={template?.model_id ?? ""}
        error={form.fieldError("model_id")}
      >
        <option value="">
          {fallback ? t("defaultModel", { name: fallback.name }) : t("defaultModelNone")}
        </option>
        {usable.map((m) => (
          <option key={m.id} value={m.id}>
            {m.name}
          </option>
        ))}
      </SelectField>
      <TextField
        id={`${p}-sort`}
        type="number"
        inputMode="numeric"
        label={t("order")}
        hint={t("orderHint")}
        defaultValue={template?.sort_order ?? 0}
      />
      <label className="flex items-start gap-3">
        <input
          type="checkbox"
          name={`${p}-published`}
          defaultChecked={template?.published ?? false}
          className="mt-1 size-4 accent-[var(--color-primary)]"
        />
        <span className="flex flex-col">
          <span className="font-medium">{t("published")}</span>
          <span className="text-text-muted text-sm">{t("publishedHint")}</span>
        </span>
      </label>
      <div>
        <Button type="submit" disabled={form.pending}>
          {form.pending ? t("saving") : template ? t("save") : t("add")}
        </Button>
      </div>
    </form>
  );
}
