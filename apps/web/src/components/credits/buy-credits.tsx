"use client";

import { useFormatter, useTranslations } from "next-intl";
import { useId, useState } from "react";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import type { PurchaseOptions, StartedPurchase } from "@/lib/types";

/** Only the providers' own secure pages are followed. */
export function safePaymentUrl(url: string): string | null {
  try {
    const parsed = new URL(url);
    return parsed.protocol === "https:" ? parsed.toString() : null;
  } catch {
    return null;
  }
}

/**
 * Picks a credit pack and a payment provider, then goes to the provider's
 * payment page. Credits are added once the provider confirms the payment.
 */
export function BuyCredits({ tenantId, options }: { tenantId: string; options: PurchaseOptions }) {
  const t = useTranslations("credits.buy");
  const format = useFormatter();
  const form = useApiForm();
  const packLegend = useId();
  const providerLegend = useId();
  const [pack, setPack] = useState(options.packs[0]?.id ?? "");
  const [provider, setProvider] = useState(options.providers[0]?.kind ?? "");
  const [leaving, setLeaving] = useState(false);
  const [broken, setBroken] = useState(false);

  async function buy() {
    setBroken(false);
    const res = await form.submit(() =>
      apiCall<StartedPurchase>("POST", `/tenants/${tenantId}/payment-orders`, {
        pack_id: pack,
        provider,
      }),
    );
    if (!res) return;
    const to = safePaymentUrl(res.data.redirect_url);
    if (!to) {
      setBroken(true);
      return;
    }
    setLeaving(true);
    window.location.assign(to);
  }

  const providerName = (kind: string) =>
    kind === "stripe" ? t("stripe") : kind === "sslcommerz" ? t("sslcommerz") : kind;

  return (
    <div className="flex flex-col gap-4">
      <fieldset className="flex flex-col gap-2">
        <legend id={packLegend} className="mb-2 font-medium">
          {t("pack")}
        </legend>
        <div className="grid gap-2 sm:grid-cols-2 lg:grid-cols-3">
          {options.packs.map((p) => (
            <label
              key={p.id}
              className="border-border has-[:checked]:border-primary flex cursor-pointer items-start gap-3 rounded-md border p-3"
            >
              <input
                type="radio"
                name="pack"
                value={p.id}
                checked={pack === p.id}
                onChange={() => setPack(p.id)}
                className="mt-1 size-4 accent-[var(--color-primary)]"
              />
              <span className="flex flex-col">
                <span className="font-medium">
                  {t("credits", { credits: format.number(Number(p.credits)) })}
                </span>
                <span className="text-text-muted text-sm">
                  {format.number(Number(p.price), { style: "currency", currency: p.currency })}
                </span>
              </span>
            </label>
          ))}
        </div>
      </fieldset>
      <fieldset className="flex flex-col gap-2">
        <legend id={providerLegend} className="mb-2 font-medium">
          {t("provider")}
        </legend>
        {options.providers.map((p) => (
          <label key={p.kind} className="flex cursor-pointer items-start gap-3">
            <input
              type="radio"
              name="provider"
              value={p.kind}
              checked={provider === p.kind}
              onChange={() => setProvider(p.kind)}
              className="mt-1 size-4 accent-[var(--color-primary)]"
            />
            <span className="flex flex-col">
              <span className="font-medium">
                {providerName(p.kind)}
                {p.sandbox ? (
                  <span className="bg-surface-muted text-text-muted ms-2 rounded px-2 py-0.5 text-xs">
                    {t("testMode")}
                  </span>
                ) : null}
              </span>
              <span className="text-text-muted text-sm">
                {p.kind === "sslcommerz" ? t("sslcommerzHint") : t("stripeHint")}
              </span>
            </span>
          </label>
        ))}
      </fieldset>
      <div className="flex flex-col items-start gap-2">
        <Button onClick={buy} disabled={form.pending || leaving || !pack || !provider}>
          {form.pending || leaving ? t("opening") : t("continue")}
        </Button>
        <p className="text-text-muted text-sm">{t("secureNote")}</p>
        {broken ? (
          <p role="alert" className="text-danger text-sm">
            {t("unavailable")}
          </p>
        ) : form.error?.code === "service_unavailable" ? (
          <p role="alert" className="text-danger text-sm">
            {t("unavailable")}
          </p>
        ) : (
          <FormAlert message={form.message} error={form.error} />
        )}
      </div>
    </div>
  );
}
