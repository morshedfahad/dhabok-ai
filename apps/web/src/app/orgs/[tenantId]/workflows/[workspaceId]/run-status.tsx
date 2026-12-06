import { getTranslations } from "next-intl/server";

import { cn } from "@dhabok/ui/cn";
import type { RunStatus } from "@/lib/types";

const TONE: Record<RunStatus, string> = {
  queued: "text-text-muted",
  running: "text-primary",
  succeeded: "text-success",
  failed: "text-danger",
  cancelled: "text-text-muted",
};

/** A run's status, as a short coloured word. */
export async function RunStatusLabel({ status }: { status: RunStatus }) {
  const t = await getTranslations("workflows");
  return (
    <span className={cn("font-medium", TONE[status])} data-testid="run-status">
      {t(`status.${status}`)}
    </span>
  );
}

const RUN_ERRORS = [
  "insufficient_credits",
  "agent_missing",
  "no_model",
  "rate_limited",
  "unavailable",
  "key_rejected",
  "deployment_not_found",
  "rejected",
  "bad_response",
  "empty_reply",
] as const;

/** The message key for a run's or step's error code. */
export function runErrorKey(
  code: string | null | undefined,
): `runError.${(typeof RUN_ERRORS)[number] | "other"}` {
  const known = RUN_ERRORS.find((c) => c === code);
  return `runError.${known ?? "other"}`;
}
