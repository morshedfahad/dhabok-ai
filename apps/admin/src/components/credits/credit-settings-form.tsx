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
import type { CreditSettings } from "@/lib/types";

/** The credit price and the credits new organizations start with. */
export function CreditSettingsForm({
  settings,
  canManage,
}: {
  settings: CreditSettings;
  canManage: boolean;
}) {
  const t = useTranslations("credits");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const [rate, setRate] = useState(settings.credits_per_usd);
  const [start, setStart] = useState(settings.starting_credits);
  const [saved, setSaved] = useState(false);

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const ok = await form.submit(() =>
      apiCall<CreditSettings>("PUT", "/admin/billing/credits", {
        credits_per_usd: rate,
        starting_credits: start,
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
          id="credits_per_usd"
          label={t("rate")}
          hint={t("rateHint")}
          inputMode="decimal"
          value={rate}
          onChange={(e) => setRate(e.target.value)}
          error={form.fieldError("credits_per_usd")}
        />
        <TextField
          id="starting_credits"
          label={t("starting")}
          hint={t("startingHint")}
          inputMode="decimal"
          value={start}
          onChange={(e) => setStart(e.target.value)}
          error={form.fieldError("starting_credits")}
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
