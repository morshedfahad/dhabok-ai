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
import type { SocialAppView } from "@/lib/types";

/**
 * The Meta app organizations connect Facebook Pages, Instagram accounts and
 * WhatsApp numbers through, with its messages webhook. The secret is never shown.
 */
export function SocialAppForm({
  app,
  redirectUri,
  webhookUrl,
  verifyToken,
  canManage,
}: {
  app: SocialAppView;
  redirectUri: string;
  webhookUrl: string;
  verifyToken: string | null;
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
    const secret = String(data.get("meta-secret") ?? "").trim();
    const ok = await form.submit(() =>
      apiCall("PUT", `/admin/social-apps/${app.provider}`, {
        app_id: String(data.get("meta-app-id") ?? "").trim(),
        app_secret: secret || null,
        enabled: data.get("meta-enabled") === "on",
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
        <p className="text-sm font-medium">{t("metaRedirect")}</p>
        <p className="text-text-muted text-sm">{t("metaRedirectHint")}</p>
        <code className="bg-surface-muted rounded-ui p-2 text-sm break-all" dir="ltr">
          {redirectUri}
        </code>
      </div>
      <div className="flex flex-col gap-1">
        <p className="text-sm font-medium">{t("metaWebhook")}</p>
        <p className="text-text-muted text-sm">{t("metaWebhookHint")}</p>
        <code className="bg-surface-muted rounded-ui p-2 text-sm break-all" dir="ltr">
          {webhookUrl}
        </code>
        <p className="text-sm font-medium">{t("metaVerifyToken")}</p>
        {verifyToken ? (
          <code className="bg-surface-muted rounded-ui p-2 text-sm break-all" dir="ltr">
            {verifyToken}
          </code>
        ) : (
          <p className="text-text-muted text-sm">{t("metaVerifyTokenLater")}</p>
        )}
      </div>
      <fieldset disabled={!canManage} className="flex flex-col gap-4">
        <legend className="sr-only">{t("metaTitle")}</legend>
        <TextField
          id="meta-app-id"
          name="meta-app-id"
          label={t("metaAppId")}
          defaultValue={app.app_id}
          maxLength={300}
          dir="ltr"
          error={form.fieldError("app_id")}
        />
        <TextField
          id="meta-secret"
          name="meta-secret"
          type="password"
          autoComplete="off"
          label={t("metaSecret")}
          hint={app.has_secret ? t("secretKeepHint") : t("secretValueHint")}
          maxLength={500}
          error={form.fieldError("app_secret")}
        />
        <label className="flex items-start gap-3">
          <input
            type="checkbox"
            name="meta-enabled"
            defaultChecked={app.enabled}
            className="mt-1 size-4 accent-[var(--color-primary)]"
          />
          <span className="flex flex-col">
            <span className="font-medium">{t("metaEnabled")}</span>
            <span className="text-text-muted text-sm">{t("metaEnabledHint")}</span>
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
