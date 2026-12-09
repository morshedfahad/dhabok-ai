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
import type { GoogleClientPage } from "@/lib/types";

/** The Google OAuth client organizations connect through. The secret is never shown. */
export function GoogleClientForm({
  client,
  canManage,
}: {
  client: GoogleClientPage;
  canManage: boolean;
}) {
  const t = useTranslations("tools");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const [saved, setSaved] = useState(false);

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const element = event.currentTarget;
    const data = new FormData(element);
    const secret = String(data.get("google-secret") ?? "").trim();
    const ok = await form.submit(() =>
      apiCall("PUT", "/admin/connectors/google", {
        client_id: String(data.get("google-client-id") ?? "").trim(),
        client_secret: secret || null,
        enabled: data.get("google-enabled") === "on",
        sign_in_enabled: data.get("google-sign-in") === "on",
      }),
    );
    if (ok) {
      setSaved(true);
      element.reset();
      router.refresh();
    }
  }

  return (
    <form onSubmit={onSubmit} noValidate className="flex max-w-2xl flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      {saved ? <Alert tone="success">{t("saved")}</Alert> : null}
      <div className="flex flex-col gap-1">
        <p className="text-sm font-medium">{t("googleRedirect")}</p>
        <p className="text-text-muted text-sm">{t("googleRedirectHint")}</p>
        <code className="bg-surface-muted rounded-ui p-2 text-sm break-all" dir="ltr">
          {client.redirect_uri}
        </code>
        <code className="bg-surface-muted rounded-ui p-2 text-sm break-all" dir="ltr">
          {client.sign_in_redirect_uri}
        </code>
      </div>
      <fieldset disabled={!canManage} className="flex flex-col gap-4">
        <legend className="sr-only">{t("googleTitle")}</legend>
        <TextField
          id="google-client-id"
          name="google-client-id"
          label={t("googleClientId")}
          defaultValue={client.client_id}
          maxLength={300}
          dir="ltr"
          error={form.fieldError("client_id")}
        />
        <TextField
          id="google-secret"
          name="google-secret"
          type="password"
          autoComplete="off"
          label={t("googleSecret")}
          hint={client.has_secret ? t("secretKeepHint") : t("secretValueHint")}
          maxLength={500}
          error={form.fieldError("client_secret")}
        />
        <label className="flex items-start gap-3">
          <input
            type="checkbox"
            name="google-enabled"
            defaultChecked={client.enabled}
            className="mt-1 size-4 accent-[var(--color-primary)]"
          />
          <span className="flex flex-col">
            <span className="font-medium">{t("googleEnabled")}</span>
            <span className="text-text-muted text-sm">{t("googleEnabledHint")}</span>
          </span>
        </label>
        <label className="flex items-start gap-3">
          <input
            type="checkbox"
            name="google-sign-in"
            defaultChecked={client.sign_in_enabled}
            className="mt-1 size-4 accent-[var(--color-primary)]"
          />
          <span className="flex flex-col">
            <span className="font-medium">{t("googleSignIn")}</span>
            <span className="text-text-muted text-sm">{t("googleSignInHint")}</span>
          </span>
        </label>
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
