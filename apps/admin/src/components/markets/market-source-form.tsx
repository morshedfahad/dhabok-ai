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
import type { MarketSourceTest, MarketSourceView } from "@/lib/types";

/** Switch a market on or off, set its play money, enter its key, and test it. */
export function MarketSourceForm({
  source,
  canManage,
}: {
  source: MarketSourceView;
  canManage: boolean;
}) {
  const t = useTranslations("markets");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const [saved, setSaved] = useState(false);
  const [test, setTest] = useState<MarketSourceTest | null>(null);
  const [testing, setTesting] = useState(false);
  const p = `market-${source.market}`;
  const needsKey = source.kind === "finnhub";

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const element = event.currentTarget;
    const data = new FormData(element);
    const key = formRaw(data, `${p}-key`);
    const ok = await form.submit(() =>
      apiCall("PUT", `/admin/markets/${source.market}`, {
        enabled: data.get(`${p}-enabled`) === "on",
        practice_cash: formString(data, `${p}-cash`),
        api_key: key === "" ? null : key,
      }),
    );
    if (ok) {
      setSaved(true);
      element.reset();
      router.refresh();
    }
  }

  async function runTest() {
    setTesting(true);
    const res = await apiCall<MarketSourceTest>("POST", `/admin/markets/${source.market}/test`, {
      symbol: needsKey ? "AAPL" : null,
    });
    setTesting(false);
    setTest(res.ok ? res.data : { ok: false, prices: 0, error: res.error.code });
  }

  return (
    <form onSubmit={onSubmit} noValidate className="flex max-w-xl flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      {saved ? <Alert tone="success">{t("saved")}</Alert> : null}
      <label className="flex items-start gap-3">
        <input
          type="checkbox"
          name={`${p}-enabled`}
          defaultChecked={source.enabled}
          disabled={!canManage}
          className="mt-1 size-4 accent-[var(--color-primary)]"
        />
        <span className="flex flex-col">
          <span className="font-medium">{t("enabled")}</span>
          <span className="text-text-muted text-sm">{t("enabledHint")}</span>
        </span>
      </label>
      <TextField
        id={`${p}-cash`}
        inputMode="numeric"
        label={t("practiceCash", { currency: source.currency })}
        hint={t("practiceCashHint")}
        defaultValue={source.practice_cash}
        disabled={!canManage}
        className="max-w-48"
        error={form.fieldError("practice_cash")}
      />
      {needsKey ? (
        <TextField
          id={`${p}-key`}
          type="password"
          label={t("apiKey")}
          hint={source.key_set ? t("apiKeyKept") : t("apiKeyHint")}
          autoComplete="new-password"
          disabled={!canManage}
          error={form.fieldError("api_key")}
        />
      ) : null}
      {canManage ? (
        <div className="flex flex-wrap items-center gap-3">
          <Button type="submit" disabled={form.pending}>
            {form.pending ? t("saving") : t("save")}
          </Button>
          <Button type="button" variant="outline" disabled={testing} onClick={() => void runTest()}>
            {testing ? t("testing") : t("test")}
          </Button>
        </div>
      ) : null}
      {test ? (
        <Alert tone={test.ok ? "success" : "danger"}>
          {test.ok
            ? t("testOk", { prices: test.prices, sample: test.sample ?? "" })
            : t("testFailed", { error: test.error ?? "?" })}
        </Alert>
      ) : null}
    </form>
  );
}
