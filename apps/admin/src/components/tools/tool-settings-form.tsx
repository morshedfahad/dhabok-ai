"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { TextAreaField, TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { adminFieldCodes } from "@/lib/field-codes";
import type { ToolSettings } from "@/lib/types";

/** One domain per line (commas and spaces also split), blanks dropped. */
export function parseDomains(text: string): string[] {
  return text
    .split(/[\s,]+/)
    .map((d) => d.trim())
    .filter(Boolean);
}

/** The domains tools may reach, and the limits for each answer. */
export function ToolSettingsForm({
  settings,
  canManage,
}: {
  settings: ToolSettings;
  canManage: boolean;
}) {
  const t = useTranslations("tools");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const [domains, setDomains] = useState(settings.allowed_domains.join("\n"));
  const [calls, setCalls] = useState(String(settings.max_calls_per_answer));
  const [timeout, setTimeoutSeconds] = useState(String(settings.timeout_seconds));
  const [size, setSize] = useState(String(settings.max_response_kb));
  const [saved, setSaved] = useState(false);

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const ok = await form.submit(() =>
      apiCall<ToolSettings>("PUT", "/admin/tools/settings", {
        allowed_domains: parseDomains(domains),
        max_calls_per_answer: Number(calls),
        timeout_seconds: Number(timeout),
        max_response_kb: Number(size),
      }),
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
        <legend className="sr-only">{t("settings")}</legend>
        <TextAreaField
          id="allowed_domains"
          label={t("domains")}
          hint={t("domainsHint")}
          rows={4}
          value={domains}
          onChange={(e) => setDomains(e.target.value)}
          error={form.fieldError("allowed_domains")}
        />
        <TextField
          id="max_calls_per_answer"
          label={t("maxCalls")}
          hint={t("maxCallsHint")}
          inputMode="numeric"
          value={calls}
          onChange={(e) => setCalls(e.target.value)}
          error={form.fieldError("max_calls_per_answer")}
        />
        <TextField
          id="timeout_seconds"
          label={t("timeout")}
          hint={t("timeoutHint")}
          inputMode="numeric"
          value={timeout}
          onChange={(e) => setTimeoutSeconds(e.target.value)}
          error={form.fieldError("timeout_seconds")}
        />
        <TextField
          id="max_response_kb"
          label={t("maxSize")}
          hint={t("maxSizeHint")}
          inputMode="numeric"
          value={size}
          onChange={(e) => setSize(e.target.value)}
          error={form.fieldError("max_response_kb")}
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
