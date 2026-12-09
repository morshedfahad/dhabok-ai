import { getTranslations } from "next-intl/server";

import { cn } from "@dhabok/ui/cn";
import type { ObjectiveStatus } from "@/lib/types";

const TONE: Record<ObjectiveStatus, string> = {
  planning: "text-primary",
  awaiting_confirmation: "text-primary",
  confirmed: "text-success",
  running: "text-primary",
  waiting: "text-text-muted",
  completed: "text-success",
  failed: "text-danger",
  cancelled: "text-text-muted",
};

/** An objective's status, as a short coloured word. */
export async function ObjectiveStatusLabel({ status }: { status: ObjectiveStatus }) {
  const t = await getTranslations("objectives");
  return (
    <span className={cn("font-medium", TONE[status])} data-testid="objective-status">
      {t(`status.${status}`)}
    </span>
  );
}

const ERRORS = [
  "plan_rejected",
  "no_model",
  "insufficient_credits",
  "module_not_enabled",
  "rate_limited",
  "unavailable",
  "key_rejected",
  "deployment_not_found",
  "rejected",
  "bad_response",
  "tasks_failed",
  "agent_missing",
  "timeout",
  "approval_expired",
  "member_stopped",
] as const;

/** The message key for an objective's error code. */
export function objectiveErrorKey(
  code: string | null | undefined,
): `error.${(typeof ERRORS)[number] | "other"}` {
  const known = ERRORS.find((e) => e === code);
  return `error.${known ?? "other"}`;
}

const STATES = [
  "registered",
  "queued",
  "starting",
  "running",
  "waiting",
  "suspended",
  "completed",
  "failed",
  "cancelled",
  "terminated",
] as const;

/** The message key for a task's state. */
export function taskStateKey(state: string): `taskState.${(typeof STATES)[number]}` {
  return `taskState.${STATES.find((s) => s === state) ?? "registered"}`;
}
