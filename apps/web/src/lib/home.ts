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
