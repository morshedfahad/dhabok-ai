"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { SelectField, TextAreaField, TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { pickText } from "@dhabok/ui/localized";
import { Trash2 } from "lucide-react";
import { useRouter } from "next/navigation";
import { useLocale, useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { LocalizedFields, readLocalized } from "@/components/modules/localized-fields";
import { adminFieldCodes } from "@/lib/field-codes";
import type {
  AgentTemplateView,
  LanguageView,
  WorkflowTemplateStep,
  WorkflowTemplateView,
} from "@/lib/types";

/** Add a workflow template, or change one. */
export function WorkflowTemplateForm({
  template,
  languages,
  agentTemplates,
}: {
  template?: WorkflowTemplateView;
  languages: LanguageView[];
  agentTemplates: AgentTemplateView[];
}) {
  const t = useTranslations("workflowTemplates");
  const locale = useLocale();
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const [saved, setSaved] = useState(false);
  const [steps, setSteps] = useState<WorkflowTemplateStep[]>(
    template?.steps ?? [{ instruction: "", agent_template_id: null }],
  );
  const p = template ? `wft-${template.id}` : "wft-new";

  function change(i: number, patch: Partial<WorkflowTemplateStep>) {
    setSteps((all) => all.map((s, j) => (j === i ? { ...s, ...patch } : s)));
  }

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const element = event.currentTarget;
    const data = new FormData(element);
    const body = {
      name: readLocalized(data, `${p}-name`, languages),
      description: readLocalized(data, `${p}-description`, languages),
      steps: steps.map((s) => ({
        instruction: s.instruction.trim(),
        agent_template_id: s.agent_template_id || null,
      })),
      published: data.get(`${p}-published`) === "on",
      sort_order: Number(data.get(`${p}-sort`) ?? 0) || 0,
    };
    const ok = await form.submit(() =>
      template
        ? apiCall("PUT", `/admin/workflows/templates/${template.id}`, body)
        : apiCall("POST", "/admin/workflows/templates", body),
    );
    if (ok) {
      setSaved(true);
      if (!template) {
        element.reset();
        setSteps([{ instruction: "", agent_template_id: null }]);
      }
      router.refresh();
    }
  }

  const stepsError = form.fieldError("steps");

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
      <fieldset className="flex flex-col gap-3">
        <legend className="font-medium">{t("steps")}</legend>
        {stepsError ? (
          <p role="alert" className="text-danger text-sm">
            {stepsError}
          </p>
        ) : null}
        <ol className="flex flex-col gap-3">
          {steps.map((step, i) => (
            <li key={i} className="border-border flex flex-col gap-3 rounded-md border p-3">
              <div className="flex items-center justify-between gap-2">
                <h3 className="font-semibold">{t("step", { n: i + 1 })}</h3>
                <Button
                  variant="outline"
                  size="sm"
                  onClick={() => setSteps((all) => all.filter((_, j) => j !== i))}
                  disabled={steps.length === 1}
                  aria-label={t("removeStep", { n: i + 1 })}
                >
                  <Trash2 aria-hidden className="size-4" />
                </Button>
              </div>
              <SelectField
                id={`${p}-step-${i}-agent`}
                label={t("agentTemplate")}
                hint={t("agentTemplateHint")}
                value={step.agent_template_id ?? ""}
                onChange={(e) => change(i, { agent_template_id: e.target.value || null })}
              >
                <option value="">{t("anyAgent")}</option>
                {agentTemplates.map((a) => (
                  <option key={a.id} value={a.id}>
                    {pickText(a.name, locale)}
                  </option>
                ))}
              </SelectField>
              <TextAreaField
                id={`${p}-step-${i}-instruction`}
                label={t("instruction")}
                hint={t("instructionHint", { input: "{{input}}", previous: "{{previous}}" })}
                rows={3}
                maxLength={4000}
                required
                value={step.instruction}
                onChange={(e) => change(i, { instruction: e.target.value })}
              />
            </li>
          ))}
        </ol>
        <div>
          <Button
            variant="outline"
            onClick={() =>
              setSteps((all) => [...all, { instruction: "", agent_template_id: null }])
            }
          >
            {t("addStep")}
          </Button>
        </div>
      </fieldset>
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
