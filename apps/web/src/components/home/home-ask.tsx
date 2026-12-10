"use client";

import { ArrowRight } from "lucide-react";
import Link from "next/link";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { objectiveConflict } from "@/components/objectives/objective-actions";
import { MicButton } from "@/components/voice/voice";
import { webFieldCodes } from "@/lib/field-codes";
import type { ObjectiveDetail } from "@/lib/types";

export const SUGGESTIONS = ["post", "replies", "outline", "plan"] as const;

/** The home question: "What do you want done?" Starts a goal the AI CEO plans first. */
export function HomeAsk({ tenantId, workspaceId }: { tenantId: string; workspaceId: string }) {
  const t = useTranslations("orgHome");
  const to = useTranslations("objectives");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: webFieldCodes });
  const [goal, setGoal] = useState("");
  const [key] = useState(() => crypto.randomUUID());

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const res = await form.submit(() =>
      apiCall<ObjectiveDetail>(
        "POST",
        `/tenants/${tenantId}/workspaces/${workspaceId}/objectives`,
        { goal, autonomy: 2, budget: null, idempotency_key: `${key}:${goal.length}` },
      ),
    );
    if (res?.data)
      router.push(`/orgs/${tenantId}/objectives/${workspaceId}/${res.data.objective.id}`);
  }

  const conflict = form.error?.code === "conflict" ? objectiveConflict(form.error.details) : null;
  const message = conflict ? to(`conflict.${conflict}`) : form.message;
  const error = form.fieldError("goal");

  return (
    <form
      onSubmit={onSubmit}
      noValidate
      className="rounded-ui border-primary bg-surface flex flex-col gap-3 border-2 p-4 md:p-5"
    >
      <FormAlert message={message} error={form.error} />
      <label htmlFor="home-goal" className="text-lg font-semibold">
        {t("ask")}
      </label>
      <textarea
        id="home-goal"
        rows={3}
        maxLength={20_000}
        value={goal}
        onChange={(e) => setGoal(e.target.value)}
        placeholder={t("askPlaceholder")}
        aria-describedby={error ? "home-goal-error" : "home-goal-hint"}
        aria-invalid={error ? true : undefined}
        className="rounded-ui border-border bg-surface focus-visible:outline-primary w-full resize-y border p-3 text-base"
      />
      {error ? (
        <p id="home-goal-error" className="text-danger text-sm">
          {error}
        </p>
      ) : (
        <p id="home-goal-hint" className="text-text-muted text-sm">
          {t("askHint")}
        </p>
      )}
      <MicButton
        tenantId={tenantId}
        disabled={form.pending}
        onText={(text) => setGoal((g) => (g.trim() ? `${g.trimEnd()} ${text}` : text))}
      />
      <div className="flex flex-wrap gap-2" role="group" aria-label={t("examples")}>
        {SUGGESTIONS.map((s) => (
          <button
            key={s}
            type="button"
            onClick={() => setGoal(t(`suggestion.${s}`))}
            className="border-border hover:bg-surface-muted min-h-11 rounded-full border px-3 text-sm"
          >
            {t(`suggestion.${s}`)}
          </button>
        ))}
      </div>
      <div className="flex flex-wrap items-center gap-3">
        <Button type="submit" disabled={form.pending || goal.trim() === ""}>
          {form.pending ? to("starting") : t("askSubmit")}
          <ArrowRight aria-hidden="true" className="size-4" />
        </Button>
        <Link
          href={`/orgs/${tenantId}/objectives`}
          className="text-primary text-sm underline underline-offset-4"
        >
          {t("moreOptions")}
        </Link>
      </div>
    </form>
  );
}
