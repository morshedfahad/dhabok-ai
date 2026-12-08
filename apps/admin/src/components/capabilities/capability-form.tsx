"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { SelectField, TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { pickText } from "@dhabok/ui/localized";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useLocale, useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { LocalizedFields, readLocalized } from "@/components/modules/localized-fields";
import { adminFieldCodes } from "@/lib/field-codes";
import type { CapabilityView, LanguageView, ToolView } from "@/lib/types";

/** Add a platform capability, or change one. The key can't change once saved. */
export function CapabilityForm({
  capability,
  languages,
  tools,
}: {
  capability?: CapabilityView;
  languages: LanguageView[];
  tools: ToolView[];
}) {
  const t = useTranslations("capabilities");
  const locale = useLocale();
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const [saved, setSaved] = useState(false);
  const p = capability ? `cap-${capability.id}` : "cap-new";

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const element = event.currentTarget;
    const data = new FormData(element);
    const body = {
      key: String(data.get(`${p}-key`) ?? capability?.key ?? "").trim(),
      name: readLocalized(data, `${p}-name`, languages),
      description: readLocalized(data, `${p}-description`, languages),
      tool_ids: data.getAll(`${p}-tools`).map(String),
      requires_approval: data.get(`${p}-approval`) === "on",
      status: String(data.get(`${p}-status`) ?? "active"),
      sort_order: Number(data.get(`${p}-sort`) ?? 0) || 0,
    };
    const ok = await form.submit(() =>
      capability
        ? apiCall("PUT", `/admin/capabilities/${capability.id}`, body)
        : apiCall("POST", "/admin/capabilities", body),
    );
    if (ok) {
      setSaved(true);
      if (!capability) element.reset();
      router.refresh();
    }
  }

  const toolsError = form.fieldError("tool_ids");

  return (
    <form onSubmit={onSubmit} noValidate className="flex max-w-2xl flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      {saved ? <Alert tone="success">{t("saved")}</Alert> : null}
      {capability ? null : (
        <TextField
          id={`${p}-key`}
          name={`${p}-key`}
          label={t("key")}
          hint={t("keyHint")}
          maxLength={63}
          required
          dir="ltr"
          error={form.fieldError("key")}
        />
      )}
      <LocalizedFields
        prefix={`${p}-name`}
        label={t("name")}
        languages={languages}
        value={capability?.name ?? {}}
        error={form.fieldError("name")}
        required
        maxLength={80}
      />
      <LocalizedFields
        prefix={`${p}-description`}
        label={t("description")}
        languages={languages}
        value={capability?.description ?? {}}
        error={form.fieldError("description")}
        maxLength={400}
      />
      <fieldset className="flex flex-col gap-2">
        <legend className="font-medium">{t("tools")}</legend>
        <p className="text-text-muted text-sm">{t("toolsHint")}</p>
        {toolsError ? (
          <p role="alert" className="text-danger text-sm">
            {toolsError}
          </p>
        ) : null}
        {tools.length === 0 ? (
          <p className="text-text-muted text-sm">{t("noTools")}</p>
        ) : (
          <ul className="flex flex-col gap-2">
            {tools.map((tool) => (
              <li key={tool.id}>
                <label className="flex items-center gap-3">
                  <input
                    type="checkbox"
                    name={`${p}-tools`}
                    value={tool.id}
                    defaultChecked={capability?.tool_ids.includes(tool.id) ?? false}
                    className="size-4 accent-[var(--color-primary)]"
                  />
                  <span>
                    {pickText(tool.name, locale)}{" "}
                    <span className="text-text-muted font-mono text-sm" dir="ltr">
                      {tool.key}
                    </span>
                  </span>
                </label>
              </li>
            ))}
          </ul>
        )}
      </fieldset>
      <label className="flex items-start gap-3">
        <input
          type="checkbox"
          name={`${p}-approval`}
          defaultChecked={capability?.requires_approval ?? false}
          className="mt-1 size-4 accent-[var(--color-primary)]"
        />
        <span>
          <span className="font-medium">{t("approval")}</span>
          <span className="text-text-muted block text-sm">{t("approvalHint")}</span>
        </span>
      </label>
      <SelectField
        id={`${p}-status`}
        name={`${p}-status`}
        label={t("status")}
        hint={t("statusHint")}
        defaultValue={capability?.status ?? "active"}
        error={form.fieldError("status")}
      >
        <option value="active">{t("active")}</option>
        <option value="archived">{t("archived")}</option>
      </SelectField>
      <TextField
        id={`${p}-sort`}
        name={`${p}-sort`}
        type="number"
        inputMode="numeric"
        label={t("order")}
        defaultValue={capability?.sort_order ?? 0}
      />
      <div>
        <Button type="submit" disabled={form.pending}>
          {form.pending ? t("saving") : capability ? t("save") : t("add")}
        </Button>
      </div>
    </form>
  );
}
