"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { SelectField, TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { formString, useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { adminFieldCodes } from "@/lib/field-codes";
import type { ModelView, ProviderView } from "@/lib/types";

/** Add a provider's deployment as a model, or change a model's settings. */
export function ModelForm({ model, providers }: { model?: ModelView; providers: ProviderView[] }) {
  const t = useTranslations("ai");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const [saved, setSaved] = useState(false);
  const p = model ? `model-${model.id}` : "model-new";

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const element = event.currentTarget;
    const data = new FormData(element);
    const body = {
      name: formString(data, `${p}-name`),
      enabled: data.get(`${p}-enabled`) === "on",
      is_default: data.get(`${p}-default`) === "on",
      input_price: formString(data, `${p}-input`),
      output_price: formString(data, `${p}-output`),
      max_output_tokens: Number(formString(data, `${p}-max`)) || 0,
      sort_order: Number(formString(data, `${p}-sort`)) || 0,
    };
    const ok = await form.submit(() =>
      model
        ? apiCall("PUT", `/admin/ai/models/${model.id}`, body)
        : apiCall("POST", "/admin/ai/models", {
            ...body,
            provider_id: formString(data, `${p}-provider`),
            deployment: formString(data, `${p}-deployment`),
          }),
    );
    if (ok) {
      setSaved(true);
      if (!model) element.reset();
      router.refresh();
    }
  }

  return (
    <form onSubmit={onSubmit} noValidate className="flex max-w-xl flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      {saved ? <Alert tone="success">{t("saved")}</Alert> : null}
      {model ? null : (
        <>
          <SelectField
            id={`${p}-provider`}
            label={t("provider")}
            error={form.fieldError("provider_id")}
          >
            {providers.map((pr) => (
              <option key={pr.id} value={pr.id}>
                {pr.name}
              </option>
            ))}
          </SelectField>
          <TextField
            id={`${p}-deployment`}
            label={t("deployment")}
            hint={t("deploymentHint")}
            defaultValue="gpt-5-mini"
            autoComplete="off"
            spellCheck={false}
            maxLength={64}
            required
            error={form.fieldError("deployment")}
          />
        </>
      )}
      <TextField
        id={`${p}-name`}
        label={t("modelName")}
        hint={t("modelNameHint")}
        defaultValue={model?.name ?? "GPT-5 mini"}
        maxLength={80}
        required
        error={form.fieldError("name")}
      />
      <div className="grid gap-4 sm:grid-cols-2">
        <TextField
          id={`${p}-input`}
          inputMode="decimal"
          label={t("inputPrice")}
          hint={t("priceHint")}
          defaultValue={model?.input_price ?? "0.25"}
          required
          error={form.fieldError("input_price")}
        />
        <TextField
          id={`${p}-output`}
          inputMode="decimal"
          label={t("outputPrice")}
          hint={t("priceHint")}
          defaultValue={model?.output_price ?? "2"}
          required
          error={form.fieldError("output_price")}
        />
      </div>
      <p className="text-text-muted text-sm">{t("priceNote")}</p>
      <div className="grid gap-4 sm:grid-cols-2">
        <TextField
          id={`${p}-max`}
          type="number"
          inputMode="numeric"
          label={t("maxOutput")}
          hint={t("maxOutputHint")}
          defaultValue={model?.max_output_tokens ?? 4000}
          error={form.fieldError("max_output_tokens")}
        />
        <TextField
          id={`${p}-sort`}
          type="number"
          inputMode="numeric"
          label={t("order")}
          hint={t("orderHint")}
          defaultValue={model?.sort_order ?? 0}
        />
      </div>
      <label className="flex items-start gap-3">
        <input
          type="checkbox"
          name={`${p}-enabled`}
          defaultChecked={model?.enabled ?? true}
          className="mt-1 size-4 accent-[var(--color-primary)]"
        />
        <span className="flex flex-col">
          <span className="font-medium">{t("modelEnabled")}</span>
          <span className="text-text-muted text-sm">{t("modelEnabledHint")}</span>
        </span>
      </label>
      <label className="flex items-start gap-3">
        <input
          type="checkbox"
          name={`${p}-default`}
          defaultChecked={model?.is_default ?? providers.length > 0}
          className="mt-1 size-4 accent-[var(--color-primary)]"
        />
        <span className="flex flex-col">
          <span className="font-medium">{t("isDefault")}</span>
          <span className="text-text-muted text-sm">{t("isDefaultHint")}</span>
        </span>
      </label>
      {form.fieldError("is_default") ? (
        <p className="text-danger text-sm">{form.fieldError("is_default")}</p>
      ) : null}
      <div>
        <Button type="submit" disabled={form.pending}>
          {form.pending ? t("saving") : model ? t("save") : t("addModel")}
        </Button>
      </div>
    </form>
  );
}
