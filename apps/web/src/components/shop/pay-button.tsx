"use client";

import { CreditCard } from "lucide-react";
import { useTranslations } from "next-intl";
import { useState } from "react";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import type { PaymentMethod } from "@/lib/shop";

/** Pays an order online (again, after a failed try). */
export function PayButton({ token, method }: { token: string; method: PaymentMethod }) {
  const t = useTranslations("store");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState(false);
  async function pay() {
    setBusy(true);
    setError(false);
    const res = await apiCall<{ redirect_url: string }>("POST", `/public/shop-orders/${token}/pay`);
    if (res.ok) {
      window.location.assign(res.data.redirect_url);
      return;
    }
    setBusy(false);
    setError(true);
  }
  return (
    <div className="flex flex-col gap-2">
      {error ? <Alert tone="danger">{t("payUnavailable")}</Alert> : null}
      <Button onClick={() => void pay()} disabled={busy} className="self-start">
        <CreditCard aria-hidden="true" className="size-4" />
        {busy ? t("opening") : t("payNow", { method: t(`method.${method}`) })}
      </Button>
    </div>
  );
}
