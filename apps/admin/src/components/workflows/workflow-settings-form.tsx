"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { adminFieldCodes } from "@/lib/field-codes";
import type { WorkflowSettings } from "@/lib/types";

/** How big workflows may be and how much each organization may run. */
export function WorkflowSettingsForm({
  settings,
  canManage,
}: {
  settings: WorkflowSettings;
  canManage: boolean;
}) {
  const t = useTranslations("workflows");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const [steps, setSteps] = useState(String(settings.max_steps));
  const [active, setActive] = useState(String(settings.max_active_runs_per_org));
  const [daily, setDaily] = useState(String(settings.max_runs_per_day_per_org));
  const [schedules, setSchedules] = useState(String(settings.max_schedules_per_org));
  const [saved, setSaved] = useState(false);

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const ok = await form.submit(() =>
      apiCall<WorkflowSettings>("PUT", "/admin/workflows/settings", {
        // Not a whole number: sent as is, so the server names the field.
        max_steps: Number(steps),
        max_active_runs_per_org: Number(active),
        max_runs_per_day_per_org: Number(daily),
        max_schedules_per_org: Number(schedules),
      }),
    );
    if (ok) {
      setSaved(true);
      router.refresh();
    }
  }

  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      {saved ? <Alert tone="success">{t("saved")}</Alert> : null}
      <fieldset disabled={!canManage} className="flex flex-col gap-4">
        <legend className="sr-only">{t("settings")}</legend>
        <TextField
          id="max_steps"
          label={t("maxSteps")}
          hint={t("maxStepsHint")}
          inputMode="numeric"
          value={steps}
          onChange={(e) => setSteps(e.target.value)}
          error={form.fieldError("max_steps")}
        />
        <TextField
          id="max_active_runs_per_org"
          label={t("maxActive")}
          hint={t("maxActiveHint")}
          inputMode="numeric"
          value={active}
          onChange={(e) => setActive(e.target.value)}
          error={form.fieldError("max_active_runs_per_org")}
        />
        <TextField
          id="max_runs_per_day_per_org"
          label={t("maxDaily")}
          hint={t("maxDailyHint")}
          inputMode="numeric"
          value={daily}
          onChange={(e) => setDaily(e.target.value)}
          error={form.fieldError("max_runs_per_day_per_org")}
        />
        <TextField
          id="max_schedules_per_org"
          label={t("maxSchedules")}
          hint={t("maxSchedulesHint")}
          inputMode="numeric"
          value={schedules}
          onChange={(e) => setSchedules(e.target.value)}
          error={form.fieldError("max_schedules_per_org")}
        />
      </fieldset>
      {canManage ? (
        <div>
          <Button type="submit" disabled={form.pending}>
            {form.pending ? t("saving") : t("save")}
          </Button>
        </div>
      ) : null}
    </form>
  );
}
