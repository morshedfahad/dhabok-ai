"use client";

import { useRouter } from "next/navigation";
import { useFormatter, useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { SelectField, TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { webFieldCodes } from "@/lib/field-codes";
import type { AgentView } from "@/lib/types";

/** Share of the monthly limit used: 0–100, or null without a limit. */
export function limitPercent(spent: number, limit: number | null | undefined): number | null {
  if (!limit || limit <= 0) return null;
  return Math.min(100, Math.floor((spent / limit) * 100));
}

/** "warn" from 80 %, "over" at 100 %. */
export function limitLevel(
  spent: number,
  limit: number | null | undefined,
): "ok" | "warn" | "over" {
  const p = limitPercent(spent, limit);
  if (p === null) return "ok";
  if (spent >= (limit ?? 0)) return "over";
  return p >= 80 ? "warn" : "ok";
}

/** The member's status as a small label. */
export function MemberState({ state }: { state: AgentView["run_state"] }) {
  const t = useTranslations("team");
  const tone =
    state === "active"
      ? "bg-success-bg text-success"
      : state === "paused"
        ? "border-border text-text border"
        : "bg-surface-muted text-text-muted";
  return <span className={`rounded-ui px-2 py-0.5 text-sm ${tone}`}>{t(`state.${state}`)}</span>;
}

/** This month's use against the limit, as a bar. */
export function SpendBar({ spent, limit }: { spent: number; limit?: number | null | undefined }) {
  const t = useTranslations("team");
  const format = useFormatter();
  const n = (v: number) => format.number(v, { maximumFractionDigits: 2 });
  const p = limitPercent(spent, limit);
  const level = limitLevel(spent, limit);
  return (
    <div className="flex flex-col gap-1">
      <p className="text-sm">
        {p === null
          ? t("spentNoLimit", { spent: n(spent) })
          : t("spentOf", { spent: n(spent), limit: n(limit ?? 0), percent: p })}
      </p>
      {p !== null ? (
        <div
          role="meter"
          aria-label={t("spentLabel")}
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={p}
          className="bg-surface-muted h-2 w-full max-w-sm overflow-hidden rounded-full"
        >
          <div
            className={`h-full ${level === "ok" ? "bg-primary" : "bg-danger"}`}
            style={{ width: `${p}%` }}
          />
        </div>
      ) : null}
    </div>
  );
}

const CONFLICTS = ["no_change", "member_stopped"] as const;

/**
 * Pause, resume, stop or replace a team member, and its monthly limit.
 * `others` are the workspace's other members (for Replace).
 */
export function TeamControls({
  tenantId,
  workspaceId,
  agent,
  others,
}: {
  tenantId: string;
  workspaceId: string;
  agent: AgentView;
  others: { id: string; name: string; run_state: AgentView["run_state"] }[];
}) {
  const t = useTranslations("team");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: webFieldCodes });
  const base = `/tenants/${tenantId}/workspaces/${workspaceId}/agents/${agent.id}`;
  const p = `team-${agent.id}`;
  const [limit, setLimit] = useState(agent.monthly_limit ? String(agent.monthly_limit) : "");
  const candidates = others.filter((o) => o.id !== agent.id && o.run_state !== "stopped");
  const [successor, setSuccessor] = useState(candidates[0]?.id ?? "");
  const level = limitLevel(agent.month_spent, agent.monthly_limit);

  async function act(action: "pause" | "resume" | "stop") {
    if (action === "stop" && !window.confirm(t("stopConfirm", { name: agent.name }))) return;
    const res = await form.submit(() => apiCall<AgentView>("POST", `${base}/${action}`));
    if (res) router.refresh();
  }

  async function saveLimit(event: FormEvent<HTMLFormElement>, remove = false) {
    event.preventDefault();
    const value = remove || limit.trim() === "" ? null : Number(limit);
    const res = await form.submit(() =>
      apiCall<AgentView>("PUT", `${base}/limit`, { monthly_limit: value }),
    );
    if (res) {
      if (remove) setLimit("");
      router.refresh();
    }
  }

  async function replace(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!successor) return;
    const res = await form.submit(() =>
      apiCall<AgentView>("POST", `${base}/replace`, { agent_id: successor }),
    );
    if (res) router.refresh();
  }

  const reason = form.error?.details?.reason;
  const conflict =
    form.error?.code === "conflict" ? CONFLICTS.find((c) => c === reason) : undefined;
  const message = conflict ? t(`conflict.${conflict}`) : form.message;

  return (
    <div className="flex flex-col gap-4">
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-sm font-medium">{t("status")}</span>
        <MemberState state={agent.run_state} />
      </div>
      <p className="text-text-muted max-w-prose text-sm">{t(`stateHint.${agent.run_state}`)}</p>
      <SpendBar spent={agent.month_spent} limit={agent.monthly_limit} />
      {level === "over" ? (
        <Alert tone="danger">{t("overLimit", { name: agent.name })}</Alert>
      ) : level === "warn" ? (
        <Alert tone="info">{t("nearLimit", { name: agent.name })}</Alert>
      ) : null}
      <FormAlert message={message} error={form.error} />
      {agent.can_manage ? (
        <>
          <div className="flex flex-wrap gap-2">
            {agent.run_state === "active" ? (
              <Button variant="outline" onClick={() => act("pause")} disabled={form.pending}>
                {t("pause")}
              </Button>
            ) : null}
            {agent.run_state !== "active" ? (
              <Button onClick={() => act("resume")} disabled={form.pending}>
                {agent.run_state === "stopped" ? t("restart") : t("resume")}
              </Button>
            ) : null}
            {agent.run_state !== "stopped" ? (
              <Button variant="outline" onClick={() => act("stop")} disabled={form.pending}>
                {t("stop")}
              </Button>
            ) : null}
          </div>
          <form onSubmit={(e) => saveLimit(e)} noValidate className="flex flex-col gap-2">
            <TextField
              id={`${p}-limit`}
              label={t("limit")}
              hint={t("limitHint")}
              type="number"
              inputMode="decimal"
              min={0}
              step="any"
              className="max-w-xs"
              value={limit}
              onChange={(e) => setLimit(e.target.value)}
              error={form.fieldError("monthly_limit")}
            />
            <div className="flex flex-wrap gap-2">
              <Button type="submit" disabled={form.pending}>
                {t("saveLimit")}
              </Button>
              {agent.monthly_limit ? (
                <Button
                  type="button"
                  variant="outline"
                  disabled={form.pending}
                  onClick={(e) => saveLimit(e as unknown as FormEvent<HTMLFormElement>, true)}
                >
                  {t("removeLimit")}
                </Button>
              ) : null}
            </div>
          </form>
          {candidates.length > 0 && agent.run_state !== "stopped" ? (
            <form onSubmit={replace} noValidate className="flex flex-col gap-2">
              <SelectField
                id={`${p}-replace`}
                label={t("replaceWith")}
                hint={t("replaceHint", { name: agent.name })}
                className="max-w-xs"
                value={successor}
                onChange={(e) => setSuccessor(e.target.value)}
                error={form.fieldError("agent_id")}
              >
                {candidates.map((c) => (
                  <option key={c.id} value={c.id}>
                    {c.name}
                  </option>
                ))}
              </SelectField>
              <div>
                <Button type="submit" variant="outline" disabled={form.pending}>
                  {t("replace")}
                </Button>
              </div>
            </form>
          ) : null}
        </>
      ) : null}
    </div>
  );
}
