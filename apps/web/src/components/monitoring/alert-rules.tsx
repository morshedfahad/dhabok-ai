"use client";

import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import type { AlertRule } from "@/lib/types";

/** A threshold the API will accept: above zero, up to 4 decimals (whole for failures). */
export function validThreshold(kind: AlertRule["kind"], raw: string): boolean {
  const t = raw.trim();
  const pattern = kind === "failures_per_hour" ? /^\d{1,10}$/ : /^\d{1,10}(\.\d{1,4})?$/;
  return pattern.test(t) && Number(t) > 0 && Number(t) <= 1_000_000_000;
}

/** One alert rule: on or off, and its limit. Read-only without `alert.manage`. */
export function AlertRuleForm({
  tenantId,
  rule,
  canManage,
}: {
  tenantId: string;
  rule: AlertRule;
  canManage: boolean;
}) {
  const t = useTranslations("monitoring.alerts");
  const router = useRouter();
  const form = useApiForm();
  const [enabled, setEnabled] = useState(rule.enabled);
  const [threshold, setThreshold] = useState(rule.threshold);
  const [saved, setSaved] = useState(false);
  const [checked, setChecked] = useState(false);
  const id = `alert-${rule.kind}`;
  const invalid = checked && !validThreshold(rule.kind, threshold);

  async function save(event: React.FormEvent) {
    event.preventDefault();
    setSaved(false);
    setChecked(true);
    if (!validThreshold(rule.kind, threshold)) return;
    const res = await form.submit(() =>
      apiCall("PUT", `/tenants/${tenantId}/monitoring/alerts/${rule.kind}`, {
        enabled,
        threshold: threshold.trim(),
      }),
    );
    if (res) {
      setSaved(true);
      router.refresh();
    }
  }

  return (
    <form onSubmit={save} className="flex flex-col gap-3" noValidate>
      <label className="flex items-start gap-3">
        <input
          type="checkbox"
          checked={enabled}
          disabled={!canManage}
          onChange={(e) => {
            setEnabled(e.target.checked);
            setSaved(false);
          }}
          className="mt-1 size-4 accent-[var(--color-primary)]"
        />
        <span className="flex flex-col">
          <span className="font-medium">{t(`kind.${rule.kind}`)}</span>
          <span className="text-text-muted text-sm">{t(`hint.${rule.kind}`)}</span>
        </span>
      </label>
      <div className="max-w-xs">
        <TextField
          id={id}
          label={t(`threshold.${rule.kind}`)}
          inputMode={rule.kind === "failures_per_hour" ? "numeric" : "decimal"}
          value={threshold}
          disabled={!canManage}
          onChange={(e) => {
            setThreshold(e.target.value);
            setSaved(false);
          }}
          aria-invalid={invalid || form.fieldError("threshold") !== undefined}
          error={
            invalid
              ? t(rule.kind === "failures_per_hour" ? "wholeNumber" : "positiveNumber")
              : form.fieldError("threshold")
          }
        />
      </div>
      {canManage ? (
        <div className="flex flex-wrap items-center gap-3">
          <Button type="submit" disabled={form.pending}>
            {t("save")}
          </Button>
          {saved ? (
            <p role="status" className="text-success text-sm">
              {t("saved")}
            </p>
          ) : null}
        </div>
      ) : null}
      <FormAlert message={form.message} error={form.error} />
    </form>
  );
}
