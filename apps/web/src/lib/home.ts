import type { ObjectiveView } from "@/lib/types";

const ACTIVE: ReadonlySet<string> = new Set(["planning", "confirmed", "running", "waiting"]);

/** Counts for the organization home tiles. */
export function homeCounts(goals: readonly ObjectiveView[], approvals: number) {
  return {
    approvals,
    toConfirm: goals.filter((g) => g.status === "awaiting_confirmation").length,
    running: goals.filter((g) => ACTIVE.has(g.status)).length,
    done: goals.filter((g) => g.status === "completed").length,
  };
}

export const SETUP_STEPS = ["team", "knowledge", "goal", "invite", "chat"] as const;
export type SetupStep = (typeof SETUP_STEPS)[number];

/** The "Finish setup" checklist: each step and whether it is done, in order. */
export function setupChecklist(done: Partial<Record<SetupStep, boolean>>) {
  const steps = SETUP_STEPS.map((key) => ({ key, done: done[key] === true }));
  return { steps, finished: steps.filter((s) => s.done).length, total: steps.length };
}

const FINISHED: ReadonlySet<string> = new Set(["completed", "failed", "cancelled", "terminated"]);

/** How far a goal's steps are: completed, finished in any way, and all. */
export function stepProgress(states: readonly string[]) {
  return {
    completed: states.filter((s) => s === "completed").length,
    finished: states.filter((s) => FINISHED.has(s)).length,
    total: states.length,
  };
}

/** Image types shown inline as a preview (never SVG, which can carry script). */
export function previewable(mediaType: string): boolean {
  return ["image/png", "image/jpeg", "image/webp", "image/gif"].includes(mediaType.toLowerCase());
}
