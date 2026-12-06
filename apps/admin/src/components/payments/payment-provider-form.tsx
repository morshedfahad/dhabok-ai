"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { formRaw, formString, useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { adminFieldCodes } from "@/lib/field-codes";
import type { PaymentProviderView } from "@/lib/types";

/**
 * Sets up Stripe or SSLCommerz: test (sandbox) or real money, on or off, and
 * its credentials. Saved secrets are never shown: leave a field empty to keep
 * it. Switching between test and real money needs the credentials again.
 */
export function PaymentProviderForm({
  provider,
  canManage,
}: {
  provider: PaymentProviderView;
  canManage: boolean;
}) {
  const t = useTranslations("payments");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const [saved, setSaved] = useState(false);
  const p = `pay-${provider.kind}`;
  const stripe = provider.kind === "stripe";

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const element = event.currentTarget;
    const data = new FormData(element);
    const secret = formRaw(data, `${p}-secret`).trim();
    const webhook = formRaw(data, `${p}-webhook`).trim();
    const ok = await form.submit(() =>
      apiCall<PaymentProviderView>("PUT", `/admin/billing/payment-providers/${provider.kind}`, {
        sandbox: data.get(`${p}-mode`) !== "live",
        enabled: data.get(`${p}-enabled`) === "on",
        account_id: stripe ? null : formString(data, `${p}-account`),
        secret: secret === "" ? null : secret,
        webhook_secret: webhook === "" ? null : webhook,
      }),
    );
    if (ok) {
      setSaved(true);
      element.reset();
      router.refresh();
    }
  }

  return (
    <form onSubmit={onSubmit} noValidate className="flex max-w-xl flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      {saved ? <Alert tone="success">{t("saved")}</Alert> : null}
      <fieldset disabled={!canManage} className="flex flex-col gap-4">
        <legend className="sr-only">
          {stripe ? t("provider.stripe") : t("provider.sslcommerz")}
        </legend>
        <fieldset className="flex flex-col gap-2">
          <legend className="font-medium">{t("mode")}</legend>
          <label className="flex items-start gap-3">
            <input
              type="radio"
              name={`${p}-mode`}
              value="sandbox"
              defaultChecked={provider.sandbox}
              className="mt-1 size-4 accent-[var(--color-primary)]"
            />
            <span className="flex flex-col">
              <span>{t("sandbox")}</span>
              <span className="text-text-muted text-sm">{t("sandboxHint")}</span>
            </span>
          </label>
          <label className="flex items-start gap-3">
            <input
              type="radio"
              name={`${p}-mode`}
              value="live"
              defaultChecked={!provider.sandbox}
              className="mt-1 size-4 accent-[var(--color-primary)]"
            />
            <span className="flex flex-col">
              <span>{t("live")}</span>
              <span className="text-text-muted text-sm">{t("liveHint")}</span>
            </span>
          </label>
        </fieldset>
        {stripe ? null : (
          <TextField
            id={`${p}-account`}
            label={t("storeId")}
            hint={t("storeIdHint")}
            defaultValue={provider.account_id ?? ""}
            autoComplete="off"
            spellCheck={false}
            className="max-w-80"
            error={form.fieldError("account_id")}
          />
        )}
        <TextField
          id={`${p}-secret`}
          type="password"
          label={stripe ? t("secretKey") : t("storePassword")}
          hint={
            provider.has_secret
              ? t("secretKept")
              : stripe
                ? t("secretKeyHint")
                : t("storePasswordHint")
          }
          autoComplete="new-password"
          error={form.fieldError("secret")}
        />
        {stripe ? (
          <TextField
            id={`${p}-webhook`}
            type="password"
            label={t("webhookSecret")}
            hint={provider.has_webhook_secret ? t("secretKept") : t("webhookSecretHint")}
            autoComplete="new-password"
            error={form.fieldError("webhook_secret")}
          />
        ) : null}
        <label className="flex items-start gap-3">
          <input
            type="checkbox"
            name={`${p}-enabled`}
            defaultChecked={provider.enabled}
            className="mt-1 size-4 accent-[var(--color-primary)]"
          />
          <span className="flex flex-col">
            <span className="font-medium">{t("enabled")}</span>
            <span className="text-text-muted text-sm">{t("enabledHint")}</span>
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
