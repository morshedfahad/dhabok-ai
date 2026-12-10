"use client";

import { loose } from "@dhabok/ui/i18n-dynamic";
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
 * A social media app organizations connect accounts through: Meta (Facebook
 * Pages, Instagram, WhatsApp, with its messages webhook), LinkedIn or X.
 * The secret is never shown.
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
  /** Meta only: the messages webhook. */
  webhookUrl?: string;
  verifyToken?: string | null;
  canManage: boolean;
}) {
  const t = useTranslations("tools");
  const p = app.provider;
  const redirectHint =
    p === "linkedin"
      ? t("linkedinRedirectHint")
      : p === "x"
        ? t("xRedirectHint")
        : p === "tiktok"
          ? t("tiktokRedirectHint")
          : t("metaRedirectHint");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const [saved, setSaved] = useState(false);

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const element = event.currentTarget;
    const data = new FormData(element);
    const secret = String(data.get(`${p}-secret`) ?? "").trim();
    const ok = await form.submit(() =>
      apiCall("PUT", `/admin/social-apps/${app.provider}`, {
        app_id: String(data.get(`${p}-app-id`) ?? "").trim(),
        app_secret: secret || null,
        enabled: data.get(`${p}-enabled`) === "on",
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
        <p className="text-text-muted text-sm">{redirectHint}</p>
        <code className="bg-surface-muted rounded-ui p-2 text-sm break-all" dir="ltr">
          {redirectUri}
        </code>
      </div>
      {webhookUrl !== undefined ? (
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
      ) : null}
      <fieldset disabled={!canManage} className="flex flex-col gap-4">
        <legend className="sr-only">{loose(t)(`${p}Title`)}</legend>
        <TextField
          id={`${p}-app-id`}
          name={`${p}-app-id`}
          label={p === "meta" ? t("metaAppId") : t("clientId")}
          defaultValue={app.app_id}
          maxLength={300}
          dir="ltr"
          error={form.fieldError("app_id")}
        />
        <TextField
          id={`${p}-secret`}
          name={`${p}-secret`}
          type="password"
          autoComplete="off"
          label={p === "meta" ? t("metaSecret") : t("clientSecret")}
          hint={app.has_secret ? t("secretKeepHint") : t("secretValueHint")}
          maxLength={500}
          error={form.fieldError("app_secret")}
        />
        <label className="flex items-start gap-3">
          <input
            type="checkbox"
            name={`${p}-enabled`}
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
