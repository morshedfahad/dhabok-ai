"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { formString, useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { adminFieldCodes } from "@/lib/field-codes";

/** The site name, shown in emails and by authenticator apps. */
export function SiteForm({ name, canManage }: { name: string; canManage: boolean }) {
  const t = useTranslations("settings");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const [saved, setSaved] = useState(false);

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const data = new FormData(event.currentTarget);
    const ok = await form.submit(() =>
      apiCall("PUT", "/admin/settings/site", { name: formString(data, "name") }),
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
        <TextField
          id="name"
          label={t("siteName")}
          hint={t("siteNameHint")}
          defaultValue={name}
          maxLength={80}
          required
          error={form.fieldError("name")}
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
