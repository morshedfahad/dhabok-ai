"use client";

import { ArrowDown, ArrowUp, Plus, Trash2 } from "lucide-react";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState, type FormEvent } from "react";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { SelectField, TextAreaField, TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { webFieldCodes } from "@/lib/field-codes";
import type { WorkflowStepInput, WorkflowView } from "@/lib/types";

const CONFLICTS = [
  "workflow_exists",
  "schedule_limit",
  "version_changed",
  "too_many_active_runs",
  "daily_run_limit",
  "run_finished",
] as const;
export type WorkflowConflict = (typeof CONFLICTS)[number];

/** The reason of a 409 answer, when the workflow pages have a message for it. */
export function workflowConflict(
  details: Record<string, unknown> | undefined,
): WorkflowConflict | null {
  const reason = details?.reason;
  return CONFLICTS.find((c) => c === reason) ?? null;
}

/** Moves the step at `index` by `by` places; out of range leaves the list as it is. */
export function moveStep<T>(steps: readonly T[], index: number, by: number): T[] {
  const to = index + by;
  if (index < 0 || index >= steps.length || to < 0 || to >= steps.length) return [...steps];
  const out = [...steps];
  const [item] = out.splice(index, 1);
  out.splice(to, 0, item as T);
  return out;
}

const INSTRUCTION_MAX = 4000;

interface AgentChoice {
  id: string;
  name: string;
}

/** A published workflow template, with its texts already in the visitor's language. */
export interface WorkflowTemplateOption {
  id: string;
  name: string;
  description: string;
  steps: { instruction: string; suggested_agent_id?: string | null }[];
}

/** A template's steps for this workspace: the suggested agent, else the first one. */
export function stepsFromTemplate(
  template: WorkflowTemplateOption,
  agents: readonly AgentChoice[],
  maxSteps: number,
): WorkflowStepInput[] {
  const first = agents[0]?.id ?? "";
  return template.steps.slice(0, Math.max(1, maxSteps)).map((s) => ({
    agent_id:
      s.suggested_agent_id && agents.some((a) => a.id === s.suggested_agent_id)
        ? s.suggested_agent_id
        : first,
    instruction: s.instruction,
  }));
}

/** Creates a workflow (no `workflow`) or saves changes; different steps make a new version. */
export function WorkflowForm({
  tenantId,
  workspaceId,
  agents,
  maxSteps,
  templates = [],
  workflow,
}: {
  tenantId: string;
  workspaceId: string;
  agents: AgentChoice[];
  maxSteps: number;
  templates?: WorkflowTemplateOption[];
  workflow?: WorkflowView;
}) {
  const t = useTranslations("workflows");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: webFieldCodes });
  const [name, setName] = useState(workflow?.name ?? "");
  const [description, setDescription] = useState(workflow?.description ?? "");
  const [steps, setSteps] = useState<WorkflowStepInput[]>(
    workflow?.steps.map((s) => ({ agent_id: s.agent_id, instruction: s.instruction })) ?? [
      { agent_id: agents[0]?.id ?? "", instruction: "" },
    ],
  );
  const [saved, setSaved] = useState(false);
  const [templateId, setTemplateId] = useState("");
  const gone = new Set(
    (workflow?.steps ?? [])
      .filter((s) => !agents.some((a) => a.id === s.agent_id))
      .map((s) => s.agent_id),
  );

  function pickTemplate(id: string) {
    setTemplateId(id);
    const tpl = templates.find((x) => x.id === id);
    if (!tpl) return;
    setName(tpl.name);
    setDescription(tpl.description);
    setSteps(stepsFromTemplate(tpl, agents, maxSteps));
  }

  function change(index: number, patch: Partial<WorkflowStepInput>) {
    setSteps((all) => all.map((s, i) => (i === index ? { ...s, ...patch } : s)));
  }

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const body = { name, description, steps };
    const base = `/tenants/${tenantId}/workspaces/${workspaceId}/workflows`;
    if (workflow) {
      const res = await form.submit(() =>
        apiCall<WorkflowView>("PUT", `${base}/${workflow.id}`, {
          ...body,
          base_version: workflow.version,
        }),
      );
      if (res) {
        setSaved(true);
        router.refresh();
      }
    } else {
      const res = await form.submit(() =>
        apiCall<WorkflowView>("POST", base, { ...body, template_id: templateId || null }),
      );
      if (res?.data) router.push(`/orgs/${tenantId}/workflows/${workspaceId}/${res.data.id}`);
    }
  }

  const conflict = form.error?.code === "conflict" ? workflowConflict(form.error.details) : null;
  const message = conflict ? t(`conflict.${conflict}`) : form.message;
  const stepsError = form.fieldError("steps");

  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
      <FormAlert message={message} error={form.error} />
      {saved ? (
        <p role="status" className="text-success text-sm">
          {t("saved")}
        </p>
      ) : null}
      {!workflow && templates.length > 0 ? (
        <SelectField
          id="template_id"
          label={t("startFrom")}
          hint={templates.find((x) => x.id === templateId)?.description || t("startFromHint")}
          value={templateId}
          onChange={(e) => pickTemplate(e.target.value)}
          error={form.fieldError("template_id")}
        >
          <option value="">{t("blank")}</option>
          {templates.map((tpl) => (
            <option key={tpl.id} value={tpl.id}>
              {tpl.name}
            </option>
          ))}
        </SelectField>
      ) : null}
      <TextField
        id="name"
        label={t("name")}
        maxLength={100}
        required
        value={name}
        onChange={(e) => setName(e.target.value)}
        error={form.fieldError("name")}
      />
      <TextField
        id="description"
        label={t("description")}
        hint={t("descriptionHint")}
        maxLength={500}
        value={description}
        onChange={(e) => setDescription(e.target.value)}
        error={form.fieldError("description")}
      />
      <fieldset className="flex flex-col gap-3" aria-describedby="steps-hint">
        <legend className="font-medium">{t("steps")}</legend>
        <p id="steps-hint" className="text-text-muted text-sm">
          {t("stepsHint", { max: maxSteps })}
        </p>
        {stepsError ? (
          <p role="alert" className="text-danger text-sm">
            {stepsError}
          </p>
        ) : null}
        <ol className="flex flex-col gap-3">
          {steps.map((step, i) => (
            <li
              key={i}
              className="border-border flex flex-col gap-3 rounded-md border p-3"
              data-testid="workflow-step"
            >
              <div className="flex flex-wrap items-center justify-between gap-2">
                <h3 className="font-semibold">{t("step", { n: i + 1 })}</h3>
                <div className="flex gap-1">
                  <Button
                    variant="outline"
                    size="sm"
                    onClick={() => setSteps((all) => moveStep(all, i, -1))}
                    disabled={i === 0}
                    aria-label={t("moveUp", { n: i + 1 })}
                  >
                    <ArrowUp aria-hidden className="size-4" />
                  </Button>
                  <Button
                    variant="outline"
                    size="sm"
                    onClick={() => setSteps((all) => moveStep(all, i, 1))}
                    disabled={i === steps.length - 1}
                    aria-label={t("moveDown", { n: i + 1 })}
                  >
                    <ArrowDown aria-hidden className="size-4" />
                  </Button>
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
              </div>
              <SelectField
                id={`step-${i}-agent`}
                label={t("agent")}
                value={step.agent_id}
                onChange={(e) => change(i, { agent_id: e.target.value })}
              >
                {gone.has(step.agent_id) ? (
                  <option value={step.agent_id}>{t("agentGone")}</option>
                ) : null}
                {agents.map((a) => (
                  <option key={a.id} value={a.id}>
                    {a.name}
                  </option>
                ))}
              </SelectField>
              <TextAreaField
                id={`step-${i}-instruction`}
                label={t("instruction")}
                hint={t("instructionHint", { input: "{{input}}", previous: "{{previous}}" })}
                rows={3}
                maxLength={INSTRUCTION_MAX}
                required
                value={step.instruction}
                onChange={(e) => change(i, { instruction: e.target.value })}
              />
            </li>
          ))}
        </ol>
        {steps.length < maxSteps ? (
          <div>
            <Button
              variant="outline"
              onClick={() =>
                setSteps((all) => [...all, { agent_id: agents[0]?.id ?? "", instruction: "" }])
              }
            >
              <Plus aria-hidden className="size-4" />
              {t("addStep")}
            </Button>
          </div>
        ) : null}
      </fieldset>
      <div>
        <Button type="submit" disabled={form.pending}>
          {workflow ? t("save") : t("create")}
        </Button>
      </div>
    </form>
  );
}
