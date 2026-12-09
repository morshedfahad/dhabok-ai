"use client";

import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { SelectField, TextAreaField, TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { webFieldCodes } from "@/lib/field-codes";
import type { WidgetView } from "@/lib/types";

/** One site per line (or comma), blanks dropped. */
export function parseOrigins(text: string): string[] {
  return text
    .split(/[\n,]/)
    .map((s) => s.trim())
    .filter((s) => s !== "");
}

/** The code a business pastes on its website. */
export function embedCode(siteOrigin: string, key: string): string {
  return `<script src="${siteOrigin}/widget.js" data-key="${key}" async></script>`;
}

/** Sets up a chat box, or changes one. */
export function WidgetForm({
  tenantId,
  workspaceId,
  agents,
  widget,
}: {
  tenantId: string;
  workspaceId: string;
  agents: { id: string; name: string }[];
  widget?: WidgetView;
}) {
  const t = useTranslations("customerChat");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: webFieldCodes });
  const p = `widget-${widget?.id ?? workspaceId}`;
  const [agentId, setAgentId] = useState(widget?.agent_id ?? agents[0]?.id ?? "");
  const [name, setName] = useState(widget?.name ?? "");
  const [greeting, setGreeting] = useState(widget?.greeting ?? "");
  const [origins, setOrigins] = useState((widget?.allowed_origins ?? []).join("\n"));
  const [cap, setCap] = useState(String(widget?.daily_credit_cap ?? 50));
  const [enabled, setEnabled] = useState(widget?.enabled ?? true);

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const body = {
      agent_id: agentId,
      name,
      greeting,
      allowed_origins: parseOrigins(origins),
      daily_credit_cap: Number(cap),
      enabled,
    };
    const base = `/tenants/${tenantId}/workspaces/${workspaceId}/chat-widgets`;
    const res = await form.submit(() =>
      widget
        ? apiCall<WidgetView>("PUT", `${base}/${widget.id}`, body)
        : apiCall<WidgetView>("POST", base, body),
    );
    if (res) {
      if (!widget) {
        setName("");
        setGreeting("");
        setOrigins("");
      }
      router.refresh();
    }
  }

  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      <div className="grid gap-4 sm:grid-cols-2">
        <TextField
          id={`${p}-name`}
          label={t("name")}
          hint={t("nameHint")}
          maxLength={80}
          required
          value={name}
          onChange={(e) => setName(e.target.value)}
          error={form.fieldError("name")}
        />
        <SelectField
          id={`${p}-agent`}
          label={t("agent")}
          hint={t("agentHint")}
          value={agentId}
          onChange={(e) => setAgentId(e.target.value)}
          error={form.fieldError("agent_id")}
        >
          {agents.map((a) => (
            <option key={a.id} value={a.id}>
              {a.name}
            </option>
          ))}
        </SelectField>
      </div>
      <TextAreaField
        id={`${p}-greeting`}
        label={t("greeting")}
        hint={t("greetingHint")}
        rows={2}
        maxLength={500}
        value={greeting}
        onChange={(e) => setGreeting(e.target.value)}
        error={form.fieldError("greeting")}
      />
      <TextAreaField
        id={`${p}-origins`}
        label={t("origins")}
        hint={t("originsHint")}
        rows={3}
        value={origins}
        onChange={(e) => setOrigins(e.target.value)}
        error={form.fieldError("allowed_origins")}
      />
      <div className="grid gap-4 sm:grid-cols-2">
        <TextField
          id={`${p}-cap`}
          label={t("cap")}
          hint={t("capHint")}
          type="number"
          inputMode="decimal"
          min={0}
          step="any"
          value={cap}
          onChange={(e) => setCap(e.target.value)}
          error={form.fieldError("daily_credit_cap")}
        />
        <label className="flex min-h-11 items-center gap-2 self-end text-sm">
          <input
            type="checkbox"
            checked={enabled}
            onChange={(e) => setEnabled(e.target.checked)}
            className="size-5"
          />
          {t("enabled")}
        </label>
      </div>
      <div>
        <Button type="submit" disabled={form.pending || agents.length === 0}>
          {widget ? t("save") : t("create")}
        </Button>
      </div>
    </form>
  );
}
