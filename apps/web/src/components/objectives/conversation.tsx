"use client";

import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState, type FormEvent } from "react";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { TextAreaField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { webFieldCodes } from "@/lib/field-codes";

/** Answers the CEO's plan with what to change; it plans again. */
export function AskForChanges({
  tenantId,
  workspaceId,
  objectiveId,
}: {
  tenantId: string;
  workspaceId: string;
  objectiveId: string;
}) {
  const t = useTranslations("objectives");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: webFieldCodes });
  const [message, setMessage] = useState("");

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const res = await form.submit(() =>
      apiCall(
        "POST",
        `/tenants/${tenantId}/workspaces/${workspaceId}/objectives/${objectiveId}/replan`,
        { changes: message },
      ),
    );
    if (res) {
      setMessage("");
      router.refresh();
    }
  }

  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-3">
      <FormAlert message={form.message} error={form.error} />
      <TextAreaField
        id={`changes-${objectiveId}`}
        label={t("askChanges")}
        hint={t("askChangesHint")}
        rows={3}
        maxLength={4000}
        value={message}
        onChange={(e) => setMessage(e.target.value)}
        error={form.fieldError("changes")}
      />
      <div>
        <Button type="submit" disabled={form.pending || message.trim() === ""}>
          {t("sendChanges")}
        </Button>
      </div>
    </form>
  );
}

/**
 * The AI CEO wants to add team members: confirming the plan says yes;
 * "Not now" asks for a plan with the current team only.
 */
export function HireRequest({
  tenantId,
  workspaceId,
  objectiveId,
  names,
  canDecide,
}: {
  tenantId: string;
  workspaceId: string;
  objectiveId: string;
  names: string[];
  canDecide: boolean;
}) {
  const t = useTranslations("team");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: webFieldCodes });

  async function notNow() {
    const res = await form.submit(() =>
      apiCall(
        "POST",
        `/tenants/${tenantId}/workspaces/${workspaceId}/objectives/${objectiveId}/replan`,
        { changes: t("notNowMessage") },
      ),
    );
    if (res) router.refresh();
  }

  return (
    <div className="flex flex-col gap-3" data-testid="hire-request">
      <h2 className="text-lg font-semibold">{t("hireTitle")}</h2>
      <p className="text-sm">{t("hireBody", { names: names.join(", ") })}</p>
      <p className="text-text-muted text-sm">{t("hireHint")}</p>
      <FormAlert message={form.message} error={form.error} />
      {canDecide ? (
        <div>
          <Button variant="outline" onClick={notNow} disabled={form.pending}>
            {t("notNow")}
          </Button>
        </div>
      ) : null}
    </div>
  );
}
