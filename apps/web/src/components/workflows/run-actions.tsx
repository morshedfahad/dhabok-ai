"use client";

import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useEffect, useState, type FormEvent } from "react";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { TextAreaField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { webFieldCodes } from "@/lib/field-codes";
import type { RunView } from "@/lib/types";

import { workflowConflict } from "./workflow-form";

/** Starts a run and opens its page. */
export function StartRun({
  tenantId,
  workspaceId,
  workflowId,
}: {
  tenantId: string;
  workspaceId: string;
  workflowId: string;
}) {
  const t = useTranslations("workflows");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: webFieldCodes });
  const [input, setInput] = useState("");

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const res = await form.submit(() =>
      apiCall<RunView>(
        "POST",
        `/tenants/${tenantId}/workspaces/${workspaceId}/workflows/${workflowId}/runs`,
        { input },
      ),
    );
    if (res?.data) router.push(`/orgs/${tenantId}/workflows/${workspaceId}/runs/${res.data.id}`);
  }

  const conflict = form.error?.code === "conflict" ? workflowConflict(form.error.details) : null;
  const message = conflict ? t(`conflict.${conflict}`) : form.message;

  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-3">
      <FormAlert message={message} error={form.error} />
      <TextAreaField
        id="input"
        label={t("input")}
        hint={t("inputHint")}
        rows={5}
        maxLength={20_000}
        value={input}
        onChange={(e) => setInput(e.target.value)}
        error={form.fieldError("input")}
      />
      <div>
        <Button type="submit" disabled={form.pending}>
          {form.pending ? t("starting") : t("start")}
        </Button>
      </div>
    </form>
  );
}

/** Cancels a run that hasn't finished. */
export function CancelRun({
  tenantId,
  workspaceId,
  runId,
}: {
  tenantId: string;
  workspaceId: string;
  runId: string;
}) {
  const t = useTranslations("workflows");
  const router = useRouter();
  const form = useApiForm();

  async function cancel() {
    if (!window.confirm(t("cancelConfirm"))) return;
    const res = await form.submit(() =>
      apiCall(
        "POST",
        `/tenants/${tenantId}/workspaces/${workspaceId}/workflow-runs/${runId}/cancel`,
      ),
    );
    if (res) router.refresh();
  }

  const conflict = form.error?.code === "conflict" ? workflowConflict(form.error.details) : null;
  const message = conflict ? t(`conflict.${conflict}`) : form.message;

  return (
    <div className="flex flex-col items-start gap-2">
      <Button variant="outline" onClick={cancel} disabled={form.pending}>
        {t("cancel")}
      </Button>
      {message ? (
        <p role="alert" className="text-danger text-sm">
          {message}
        </p>
      ) : null}
    </div>
  );
}

/** Reloads the page's data every few seconds while a run is going. */
export function RefreshWhileActive({ active, every = 3000 }: { active: boolean; every?: number }) {
  const router = useRouter();
  useEffect(() => {
    if (!active) return;
    const id = window.setInterval(() => router.refresh(), every);
    return () => window.clearInterval(id);
  }, [active, every, router]);
  return null;
}
