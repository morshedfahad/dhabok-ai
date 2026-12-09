"use client";

import { useRouter } from "next/navigation";
import { useFormatter, useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { SelectField, TextAreaField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { webFieldCodes } from "@/lib/field-codes";
import type { TaskComments } from "@/lib/types";

/** States in which a step can still go to another member. */
export const MOVABLE = ["registered", "queued", "suspended"] as const;

export function canMove(state: string): boolean {
  return MOVABLE.some((s) => s === state);
}

/**
 * A step's comments, loaded when opened, with a box to add one and a way
 * to give the step to another member while it hasn't started.
 */
export function StepThread({
  tenantId,
  workspaceId,
  objectiveId,
  taskId,
  state,
  agentId,
  members,
}: {
  tenantId: string;
  workspaceId: string;
  objectiveId: string;
  taskId: string;
  state: string;
  agentId: string | null;
  members: { id: string; name: string }[];
}) {
  const t = useTranslations("team");
  const format = useFormatter();
  const router = useRouter();
  const form = useApiForm({ fieldCodes: webFieldCodes });
  const base = `/tenants/${tenantId}/workspaces/${workspaceId}/objectives/${objectiveId}/tasks/${taskId}`;
  const [thread, setThread] = useState<TaskComments | null>(null);
  const [failed, setFailed] = useState(false);
  const [body, setBody] = useState("");
  const others = members.filter((m) => m.id !== agentId);
  const [to, setTo] = useState(others[0]?.id ?? "");
  const p = `step-${taskId}`;

  async function load() {
    if (thread) return;
    const res = await apiCall<TaskComments>("GET", `${base}/comments`);
    if (res.ok && res.data) setThread(res.data);
    else setFailed(true);
  }

  async function send(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const res = await form.submit(() =>
      apiCall<TaskComments>("POST", `${base}/comments`, { body }),
    );
    if (res?.data) {
      setThread(res.data);
      setBody("");
    }
  }

  async function move(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!to) return;
    const res = await form.submit(() =>
      apiCall<TaskComments>("POST", `${base}/reassign`, { agent_id: to }),
    );
    if (res?.data) {
      setThread(res.data);
      router.refresh();
    }
  }

  const started = form.error?.code === "conflict" && form.error.details?.reason === "step_started";
  const count = thread?.comments.length;

  return (
    <details
      onToggle={(e) => {
        if ((e.target as HTMLDetailsElement).open) void load();
      }}
    >
      <summary className="text-primary cursor-pointer text-sm">
        {count ? t("commentsCount", { count }) : t("comments")}
      </summary>
      <div className="mt-2 flex flex-col gap-3">
        {failed ? <p className="text-danger text-sm">{t("commentsFailed")}</p> : null}
        {thread === null && !failed ? (
          <p className="text-text-muted text-sm">{t("loading")}</p>
        ) : null}
        {thread && thread.comments.length === 0 ? (
          <p className="text-text-muted text-sm">{t("noComments")}</p>
        ) : null}
        {thread && thread.comments.length > 0 ? (
          <ol className="flex flex-col gap-2">
            {thread.comments.map((c) => (
              <li
                key={c.id}
                className={
                  c.author === "system"
                    ? "text-text-muted text-sm"
                    : "bg-surface-muted rounded-ui flex flex-col gap-1 p-3"
                }
              >
                {c.author === "system" ? (
                  <span>
                    {t("moved", { change: c.body })}
                    {" · "}
                    {format.dateTime(new Date(c.created_at), {
                      dateStyle: "medium",
                      timeStyle: "short",
                    })}
                  </span>
                ) : (
                  <>
                    <span className="text-text-muted text-xs">
                      {c.author_name ?? t("formerMember")}
                      {" · "}
                      {format.dateTime(new Date(c.created_at), {
                        dateStyle: "medium",
                        timeStyle: "short",
                      })}
                    </span>
                    <span className="text-sm break-words whitespace-pre-wrap">{c.body}</span>
                  </>
                )}
              </li>
            ))}
          </ol>
        ) : null}
        <FormAlert
          message={started ? t("conflict.step_started") : form.message}
          error={form.error}
        />
        {thread?.can_comment ? (
          <form onSubmit={send} noValidate className="flex flex-col gap-2">
            <TextAreaField
              id={`${p}-body`}
              label={t("addComment")}
              hint={t("commentHint")}
              rows={3}
              maxLength={4000}
              value={body}
              onChange={(e) => setBody(e.target.value)}
              error={form.fieldError("body")}
            />
            <div>
              <Button type="submit" disabled={form.pending || body.trim() === ""}>
                {t("send")}
              </Button>
            </div>
          </form>
        ) : null}
        {thread?.can_comment && canMove(state) && others.length > 0 ? (
          <form onSubmit={move} noValidate className="flex flex-col gap-2">
            <SelectField
              id={`${p}-move`}
              label={t("giveTo")}
              hint={t("giveToHint")}
              className="max-w-xs"
              value={to}
              onChange={(e) => setTo(e.target.value)}
              error={form.fieldError("agent_id")}
            >
              {others.map((m) => (
                <option key={m.id} value={m.id}>
                  {m.name}
                </option>
              ))}
            </SelectField>
            <div>
              <Button type="submit" variant="outline" disabled={form.pending}>
                {t("move")}
              </Button>
            </div>
          </form>
        ) : null}
      </div>
    </details>
  );
}
