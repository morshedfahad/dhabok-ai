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
import type { ApprovalView, ObjectiveDetail } from "@/lib/types";

const CONFLICTS = [
  "too_many_planning",
  "daily_objective_limit",
  "not_awaiting_confirmation",
  "suggest_only",
  "plan_outdated",
  "objective_finished",
  "cannot_replan",
  "idempotency_key_used",
  "agent_exists",
  "approval_decided",
  "schedule_limit",
] as const;
export type ObjectiveConflict = (typeof CONFLICTS)[number];

/** The reason of a 409 from the objectives API, if it is one we explain. */
export function objectiveConflict(
  details: Record<string, unknown> | undefined,
): ObjectiveConflict | null {
  const reason = details?.reason;
  return CONFLICTS.find((c) => c === reason) ?? null;
}

/** Gives the Master AI CEO a goal, then opens it. */
export function NewObjective({ tenantId, workspaceId }: { tenantId: string; workspaceId: string }) {
  const t = useTranslations("objectives");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: webFieldCodes });
  const [goal, setGoal] = useState("");
  const [budget, setBudget] = useState("");
  const [autonomy, setAutonomy] = useState("2");
  // One key per goal typed, so a double click doesn't start two.
  const [key] = useState(() => crypto.randomUUID());
  const p = `objective-${workspaceId}`;

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const res = await form.submit(() =>
      apiCall<ObjectiveDetail>(
        "POST",
        `/tenants/${tenantId}/workspaces/${workspaceId}/objectives`,
        {
          goal,
          autonomy: Number(autonomy),
          budget: budget.trim() === "" ? null : Number(budget),
          idempotency_key: `${key}:${goal.length}`,
        },
      ),
    );
    if (res?.data)
      router.push(`/orgs/${tenantId}/objectives/${workspaceId}/${res.data.objective.id}`);
  }

  const conflict = form.error?.code === "conflict" ? objectiveConflict(form.error.details) : null;
  const message = conflict ? t(`conflict.${conflict}`) : form.message;

  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
      <FormAlert message={message} error={form.error} />
      <TextAreaField
        id={`${p}-goal`}
        label={t("goal")}
        hint={t("goalHint")}
        rows={5}
        maxLength={20_000}
        required
        value={goal}
        onChange={(e) => setGoal(e.target.value)}
        error={form.fieldError("goal")}
      />
      <div className="grid gap-4 sm:grid-cols-2">
        <SelectField
          id={`${p}-autonomy`}
          label={t("autonomy")}
          hint={t("autonomyHint")}
          value={autonomy}
          onChange={(e) => setAutonomy(e.target.value)}
          error={form.fieldError("autonomy")}
        >
          <option value="2">{t("autonomy2")}</option>
          <option value="1">{t("autonomy1")}</option>
          <option value="3">{t("autonomy3")}</option>
        </SelectField>
        <TextField
          id={`${p}-budget`}
          type="number"
          inputMode="decimal"
          min={0}
          label={t("budget")}
          hint={t("budgetHint")}
          value={budget}
          onChange={(e) => setBudget(e.target.value)}
          error={form.fieldError("budget")}
        />
      </div>
      <div>
        <Button type="submit" disabled={form.pending || goal.trim() === ""}>
          {form.pending ? t("starting") : t("start")}
        </Button>
      </div>
    </form>
  );
}

/** Confirm, plan again or cancel, as the objective allows. */
export function ObjectiveActions({
  tenantId,
  workspaceId,
  detail,
}: {
  tenantId: string;
  workspaceId: string;
  detail: ObjectiveDetail;
}) {
  const t = useTranslations("objectives");
  const router = useRouter();
  const form = useApiForm();
  const budgetForm = useApiForm({ fieldCodes: webFieldCodes });
  const [budget, setBudget] = useState("");
  const status = detail.objective.status;
  const canRaise = detail.can_cancel && (status === "running" || status === "waiting");
  const base = `/tenants/${tenantId}/workspaces/${workspaceId}/objectives/${detail.objective.id}`;

  async function act(action: "confirm" | "replan" | "cancel") {
    if (action === "cancel" && !window.confirm(t("cancelConfirm"))) return;
    const res = await form.submit(() => apiCall("POST", `${base}/${action}`));
    if (res) router.refresh();
  }

  async function runAgain() {
    const res = await form.submit(() => apiCall<ObjectiveDetail>("POST", `${base}/again`));
    if (res?.data)
      router.push(`/orgs/${tenantId}/objectives/${workspaceId}/${res.data.objective.id}`);
  }

  async function raise(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const res = await budgetForm.submit(() =>
      apiCall("POST", `${base}/budget`, { budget: Number(budget) }),
    );
    if (res) {
      setBudget("");
      router.refresh();
    }
  }

  const conflict = form.error?.code === "conflict" ? objectiveConflict(form.error.details) : null;
  const message = conflict ? t(`conflict.${conflict}`) : form.message;
  if (!detail.can_confirm && !detail.can_replan && !detail.can_cancel && !detail.can_run_again)
    return null;

  return (
    <div className="flex flex-col items-start gap-2">
      <div className="flex flex-wrap gap-2">
        {detail.can_confirm ? (
          <Button onClick={() => act("confirm")} disabled={form.pending}>
            {t("confirm")}
          </Button>
        ) : null}
        {detail.can_replan ? (
          <Button variant="outline" onClick={() => act("replan")} disabled={form.pending}>
            {t("replan")}
          </Button>
        ) : null}
        {detail.can_cancel ? (
          <Button variant="outline" onClick={() => act("cancel")} disabled={form.pending}>
            {t("cancel")}
          </Button>
        ) : null}
        {detail.can_run_again ? (
          <Button variant="outline" onClick={runAgain} disabled={form.pending}>
            {t("runAgain")}
          </Button>
        ) : null}
      </div>
      {message ? (
        <p role="alert" className="text-danger text-sm">
          {message}
        </p>
      ) : null}
      {canRaise ? (
        <form onSubmit={raise} noValidate className="flex flex-wrap items-end gap-2">
          <TextField
            id={`budget-${detail.objective.id}`}
            type="number"
            inputMode="decimal"
            min={0}
            label={t("newBudget")}
            value={budget}
            onChange={(e) => setBudget(e.target.value)}
            error={budgetForm.fieldError("budget")}
          />
          <Button
            type="submit"
            variant="outline"
            disabled={budgetForm.pending || budget.trim() === ""}
          >
            {t("raiseBudget")}
          </Button>
        </form>
      ) : null}
    </div>
  );
}

/** Approve or decline one call an agent is waiting on. */
export function ApprovalActions({
  tenantId,
  workspaceId,
  objectiveId,
  approval,
}: {
  tenantId: string;
  workspaceId: string;
  objectiveId: string;
  approval: ApprovalView;
}) {
  const t = useTranslations("objectives");
  const router = useRouter();
  const form = useApiForm();

  async function decide(approve: boolean) {
    const res = await form.submit(() =>
      apiCall(
        "POST",
        `/tenants/${tenantId}/workspaces/${workspaceId}/objectives/${objectiveId}/approvals/${approval.id}`,
        { approve },
      ),
    );
    if (res) router.refresh();
  }

  const conflict = form.error?.code === "conflict" ? objectiveConflict(form.error.details) : null;
  const message = conflict ? t(`conflict.${conflict}`) : form.message;

  return (
    <div className="flex flex-col items-start gap-2">
      <div className="flex flex-wrap gap-2">
        <Button onClick={() => decide(true)} disabled={form.pending}>
          {t("approve")}
        </Button>
        <Button variant="outline" onClick={() => decide(false)} disabled={form.pending}>
          {t("decline")}
        </Button>
      </div>
      {message ? (
        <p role="alert" className="text-danger text-sm">
          {message}
        </p>
      ) : null}
    </div>
  );
}
