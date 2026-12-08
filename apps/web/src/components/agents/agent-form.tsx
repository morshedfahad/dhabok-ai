"use client";

import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState, type FormEvent } from "react";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { SelectField, TextAreaField, TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { webFieldCodes } from "@/lib/field-codes";
import type { AgentView, ModelChoice } from "@/lib/types";

/** A template, with its name and description already in the visitor's language. */
export interface TemplateOption {
  id: string;
  name: string;
  description: string;
  instructions: string;
  model_id?: string | null;
}

/** A tool, with its name and summary already in the visitor's language. */
export interface ToolOption {
  id: string;
  name: string;
  summary: string;
}

/** A capability, with its name and description already in the visitor's language. */
export interface CapabilityOption {
  key: string;
  name: string;
  description: string;
  requires_approval: boolean;
}

/** Most tools on one agent (as the server allows). */
export const MAX_TOOLS = 10;

/** Most capabilities on one agent (as the server allows). */
export const MAX_CAPABILITIES = 20;

/** Ticks or unticks a tool or capability, keeping the order they were chosen in. */
export function toggleTool(ids: string[], id: string, on: boolean): string[] {
  if (on) return ids.includes(id) ? ids : [...ids, id];
  return ids.filter((x) => x !== id);
}

const CONFLICTS = ["agent_exists", "version_changed", "model_unavailable"] as const;
type Conflict = (typeof CONFLICTS)[number];

/** The reason of a 409 answer, when the form has its own message for it. */
export function conflictReason(details: Record<string, unknown> | undefined): Conflict | null {
  const reason = details?.reason;
  return CONFLICTS.find((c) => c === reason) ?? null;
}

const INSTRUCTIONS_MAX = 20_000;

/**
 * Creates an agent (no `agent`) or saves changes to one. A changed setup
 * (instructions, model, knowledge) becomes a new version on the server.
 */
export function AgentForm({
  tenantId,
  workspaceId,
  models,
  templates = [],
  knowledge = false,
  tools = [],
  capabilities = [],
  agent,
}: {
  tenantId: string;
  workspaceId: string;
  models: ModelChoice[];
  templates?: TemplateOption[];
  /** The organization has the knowledge module. */
  knowledge?: boolean;
  /** Switched-on tools the agent may use. */
  tools?: ToolOption[];
  /** Active capabilities the agent may offer. */
  capabilities?: CapabilityOption[];
  agent?: AgentView;
}) {
  const t = useTranslations("agents");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: webFieldCodes });
  const [templateId, setTemplateId] = useState("");
  const [name, setName] = useState(agent?.name ?? "");
  const [description, setDescription] = useState(agent?.description ?? "");
  const [instructions, setInstructions] = useState(agent?.instructions ?? "");
  const [modelId, setModelId] = useState(agent?.model_id ?? "");
  const [useKnowledge, setUseKnowledge] = useState(agent?.use_knowledge ?? false);
  const [toolIds, setToolIds] = useState<string[]>(agent?.tool_ids ?? []);
  // Tools the agent has that are no longer offered (switched off).
  const offTools = toolIds.filter((id) => !tools.some((x) => x.id === id));
  const [role, setRole] = useState(agent?.role ?? "");
  const [goal, setGoal] = useState(agent?.goal ?? "");
  const [background, setBackground] = useState(agent?.background ?? "");
  const [capKeys, setCapKeys] = useState<string[]>(agent?.capability_keys ?? []);
  // Capabilities the agent has that were archived since.
  const offCaps = capKeys.filter((k) => !capabilities.some((c) => c.key === k));
  const [saved, setSaved] = useState(false);

  const fallback = models.find((m) => m.is_default);
  // Keep a switched-off model selectable while it's the agent's current one.
  const current =
    agent?.model_id && !models.some((m) => m.id === agent.model_id)
      ? { id: agent.model_id, name: t("modelOffOption", { name: agent.model_name ?? "" }) }
      : null;

  function pickTemplate(id: string) {
    setTemplateId(id);
    const tpl = templates.find((x) => x.id === id);
    if (!tpl) return;
    setName(tpl.name);
    setDescription(tpl.description);
    setInstructions(tpl.instructions);
    setModelId(tpl.model_id && models.some((m) => m.id === tpl.model_id) ? tpl.model_id : "");
  }

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const body = {
      name,
      description,
      instructions,
      model_id: modelId || null,
      use_knowledge: useKnowledge,
      tool_ids: toolIds,
      role,
      goal,
      background,
      capability_keys: capKeys,
    };
    const base = `/tenants/${tenantId}/workspaces/${workspaceId}/agents`;
    if (agent) {
      const res = await form.submit(() =>
        apiCall<AgentView>("PUT", `${base}/${agent.id}`, { ...body, base_version: agent.version }),
      );
      if (res) {
        setSaved(true);
        router.refresh();
      }
    } else {
      const res = await form.submit(() =>
        apiCall<AgentView>("POST", base, { ...body, template_id: templateId || null }),
      );
      if (res?.data) router.push(`/orgs/${tenantId}/agents/${workspaceId}/${res.data.id}`);
    }
  }

  const conflict = form.error?.code === "conflict" ? conflictReason(form.error.details) : null;
  const message = conflict ? t(`conflict.${conflict}`) : form.message;
  const chosenTemplate = templates.find((x) => x.id === templateId);

  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
      <FormAlert message={message} error={form.error} />
      {saved ? (
        <p role="status" className="text-success text-sm">
          {t("saved")}
        </p>
      ) : null}
      {!agent && templates.length > 0 ? (
        <SelectField
          id="template_id"
          label={t("startFrom")}
          hint={chosenTemplate?.description || t("startFromHint")}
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
      <TextAreaField
        id="instructions"
        label={t("instructions")}
        hint={t("instructionsHint")}
        rows={10}
        maxLength={INSTRUCTIONS_MAX}
        required
        value={instructions}
        onChange={(e) => setInstructions(e.target.value)}
        error={form.fieldError("instructions")}
      />
      <SelectField
        id="model_id"
        label={t("model")}
        hint={t("modelHint")}
        value={modelId}
        onChange={(e) => setModelId(e.target.value)}
        error={form.fieldError("model_id")}
      >
        <option value="">
          {fallback ? t("defaultModel", { name: fallback.name }) : t("defaultModelNone")}
        </option>
        {current ? <option value={current.id}>{current.name}</option> : null}
        {models.map((m) => (
          <option key={m.id} value={m.id}>
            {m.name}
          </option>
        ))}
      </SelectField>
      <fieldset className="flex flex-col gap-4">
        <legend className="font-medium">{t("profile")}</legend>
        <p className="text-text-muted text-sm">{t("profileHint")}</p>
        <TextField
          id="role"
          label={t("role")}
          hint={t("roleHint")}
          maxLength={100}
          value={role}
          onChange={(e) => setRole(e.target.value)}
          error={form.fieldError("role")}
        />
        <TextAreaField
          id="goal"
          label={t("goal")}
          hint={t("goalHint")}
          rows={2}
          maxLength={1000}
          value={goal}
          onChange={(e) => setGoal(e.target.value)}
          error={form.fieldError("goal")}
        />
        <TextAreaField
          id="background"
          label={t("background")}
          hint={t("backgroundHint")}
          rows={3}
          maxLength={2000}
          value={background}
          onChange={(e) => setBackground(e.target.value)}
          error={form.fieldError("background")}
        />
        {capabilities.length > 0 || offCaps.length > 0 ? (
          <fieldset className="flex flex-col gap-2">
            <legend className="text-sm font-medium">{t("capabilities")}</legend>
            <p className="text-text-muted text-sm">
              {t("capabilitiesHint", { max: MAX_CAPABILITIES })}
            </p>
            {form.fieldError("capability_keys") ? (
              <p role="alert" className="text-danger text-sm">
                {form.fieldError("capability_keys")}
              </p>
            ) : null}
            {capabilities.map((cap) => (
              <label key={cap.key} className="flex items-start gap-3">
                <input
                  type="checkbox"
                  checked={capKeys.includes(cap.key)}
                  disabled={!capKeys.includes(cap.key) && capKeys.length >= MAX_CAPABILITIES}
                  onChange={(e) => setCapKeys((k) => toggleTool(k, cap.key, e.target.checked))}
                  className="mt-1 size-4 accent-[var(--color-primary)]"
                />
                <span className="flex flex-col">
                  <span className="font-medium">
                    {cap.name}
                    {cap.requires_approval ? (
                      <span className="text-text-muted text-sm font-normal">
                        {" · "}
                        {t("needsApproval")}
                      </span>
                    ) : null}
                  </span>
                  {cap.description ? (
                    <span className="text-text-muted text-sm">{cap.description}</span>
                  ) : null}
                </span>
              </label>
            ))}
            {offCaps.map((key) => (
              <label key={key} className="flex items-start gap-3">
                <input
                  type="checkbox"
                  checked
                  onChange={() => setCapKeys((k) => toggleTool(k, key, false))}
                  className="mt-1 size-4 accent-[var(--color-primary)]"
                />
                <span className="text-text-muted">{t("capabilityOff", { key })}</span>
              </label>
            ))}
          </fieldset>
        ) : null}
      </fieldset>
      {knowledge || useKnowledge ? (
        <label className="flex items-start gap-3">
          <input
            type="checkbox"
            name="use_knowledge"
            checked={useKnowledge}
            onChange={(e) => setUseKnowledge(e.target.checked)}
            className="mt-1 size-4 accent-[var(--color-primary)]"
          />
          <span className="flex flex-col">
            <span className="font-medium">{t("useKnowledge")}</span>
            <span className="text-text-muted text-sm">{t("useKnowledgeHint")}</span>
          </span>
        </label>
      ) : null}
      {tools.length > 0 || offTools.length > 0 ? (
        <fieldset className="flex flex-col gap-2">
          <legend className="font-medium">{t("tools")}</legend>
          <p className="text-text-muted text-sm">{t("toolsHint", { max: MAX_TOOLS })}</p>
          {form.fieldError("tool_ids") ? (
            <p role="alert" className="text-danger text-sm">
              {form.fieldError("tool_ids")}
            </p>
          ) : null}
          {tools.map((tool) => (
            <label key={tool.id} className="flex items-start gap-3">
              <input
                type="checkbox"
                checked={toolIds.includes(tool.id)}
                disabled={!toolIds.includes(tool.id) && toolIds.length >= MAX_TOOLS}
                onChange={(e) => setToolIds((ids) => toggleTool(ids, tool.id, e.target.checked))}
                className="mt-1 size-4 accent-[var(--color-primary)]"
              />
              <span className="flex flex-col">
                <span className="font-medium">{tool.name}</span>
                {tool.summary ? (
                  <span className="text-text-muted text-sm">{tool.summary}</span>
                ) : null}
              </span>
            </label>
          ))}
          {offTools.map((id) => (
            <label key={id} className="flex items-start gap-3">
              <input
                type="checkbox"
                checked
                onChange={() => setToolIds((ids) => toggleTool(ids, id, false))}
                className="mt-1 size-4 accent-[var(--color-primary)]"
              />
              <span className="text-text-muted">{t("toolOff")}</span>
            </label>
          ))}
        </fieldset>
      ) : null}
      <div>
        <Button type="submit" disabled={form.pending}>
          {agent ? t("save") : t("create")}
        </Button>
      </div>
    </form>
  );
}

/** Makes an old version current again (as a new version). */
export function RestoreButton({
  tenantId,
  workspaceId,
  agentId,
  version,
}: {
  tenantId: string;
  workspaceId: string;
  agentId: string;
  version: number;
}) {
  const t = useTranslations("agents");
  const router = useRouter();
  const form = useApiForm();

  async function restore() {
    if (!window.confirm(t("restoreConfirm", { version }))) return;
    const res = await form.submit(() =>
      apiCall(
        "POST",
        `/tenants/${tenantId}/workspaces/${workspaceId}/agents/${agentId}/versions/${version}/restore`,
      ),
    );
    if (res) router.refresh();
  }

  const conflict = form.error?.code === "conflict" ? form.error.details?.reason : null;
  const message =
    conflict === "model_unavailable"
      ? t("conflict.restore_model_unavailable")
      : conflict === "already_current"
        ? t("conflict.already_current")
        : form.message;

  return (
    <div className="flex flex-col items-start gap-2">
      <Button
        variant="outline"
        size="sm"
        onClick={restore}
        disabled={form.pending}
        aria-label={t("restoreLabel", { version })}
      >
        {t("restore")}
      </Button>
      {message ? (
        <p role="alert" className="text-danger text-sm">
          {message}
        </p>
      ) : null}
    </div>
  );
}
