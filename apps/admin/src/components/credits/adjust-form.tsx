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
import type { TenantCredits } from "@/lib/types";

/** Adds (positive) or removes (negative) an organization's credits. */
export function AdjustForm({ tenantId }: { tenantId: string }) {
  const t = useTranslations("credits");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const [amount, setAmount] = useState("");
  const [reason, setReason] = useState("");
  const [done, setDone] = useState<string | null>(null);

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setDone(null);
    const res = await form.submit(() =>
      apiCall<TenantCredits>("POST", `/admin/tenants/${encodeURIComponent(tenantId)}/credits`, {
        amount,
        reason,
      }),
    );
    if (res?.data) {
      setDone(res.data.balance);
      setAmount("");
      setReason("");
      router.refresh();
    }
  }

  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      {done !== null ? <Alert tone="success">{t("adjusted")}</Alert> : null}
      <TextField
        id="amount"
        label={t("amount")}
        hint={t("amountHint")}
        inputMode="decimal"
        required
        value={amount}
        onChange={(e) => setAmount(e.target.value)}
        error={form.fieldError("amount")}
      />
      <TextField
        id="reason"
        label={t("reason")}
        hint={t("reasonHint")}
        maxLength={200}
        required
        value={reason}
        onChange={(e) => setReason(e.target.value)}
        error={form.fieldError("reason")}
      />
      <div>
        <Button type="submit" disabled={form.pending}>
          {form.pending ? t("saving") : t("apply")}
        </Button>
      </div>
    </form>
  );
}
