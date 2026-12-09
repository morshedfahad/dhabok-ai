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
import type { WorkforceSettings } from "@/lib/types";

/** How much AI workforce work each organization may start and run. */
export function WorkforceSettingsForm({
  settings,
  canManage,
}: {
  settings: WorkforceSettings;
  canManage: boolean;
}) {
  const t = useTranslations("workforce");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const [daily, setDaily] = useState(String(settings.max_objectives_per_day_per_org));
  const [planning, setPlanning] = useState(String(settings.max_planning_per_org));
  const [parallel, setParallel] = useState(String(settings.max_parallel_tasks_per_org));
  const [saved, setSaved] = useState(false);

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const ok = await form.submit(() =>
      apiCall<WorkforceSettings>("PUT", "/admin/workforce/settings", {
        max_objectives_per_day_per_org: Number(daily),
        max_planning_per_org: Number(planning),
        max_parallel_tasks_per_org: Number(parallel),
      }),
    );
    if (ok) {
      setSaved(true);
      router.refresh();
    }
  }

  const fields = [
    ["max_objectives_per_day_per_org", "maxDaily", daily, setDaily],
    ["max_planning_per_org", "maxPlanning", planning, setPlanning],
    ["max_parallel_tasks_per_org", "maxParallel", parallel, setParallel],
  ] as const;

  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      {saved ? <Alert tone="success">{t("saved")}</Alert> : null}
      <fieldset disabled={!canManage} className="flex flex-col gap-4">
        <legend className="sr-only">{t("limits")}</legend>
        {fields.map(([id, key, value, set]) => (
          <TextField
            key={id}
            id={id}
            label={t(key)}
            hint={t(`${key}Hint`)}
            inputMode="numeric"
            value={value}
            onChange={(e) => set(e.target.value)}
            error={form.fieldError(id)}
          />
        ))}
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
