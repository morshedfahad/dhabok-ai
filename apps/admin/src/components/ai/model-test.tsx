"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";

import type { ModelTestResult } from "@/lib/types";

const KNOWN_ERRORS = [
  "key_rejected",
  "deployment_not_found",
  "rate_limited",
  "rejected",
  "unavailable",
  "bad_response",
] as const;

/** Sends a short message to the model and shows the reply, tokens and cost. */
export function ModelTest({ modelId, name }: { modelId: string; name: string }) {
  const t = useTranslations("ai");
  const router = useRouter();
  const test = useApiForm();
  const [result, setResult] = useState<ModelTestResult | null>(null);

  async function run() {
    setResult(null);
    const res = await test.submit(() =>
      apiCall<ModelTestResult>("POST", `/admin/ai/models/${modelId}/test`),
    );
    if (res?.data) {
      setResult(res.data);
      router.refresh();
    }
  }

  const error = result?.error;
  const known = KNOWN_ERRORS.find((k) => k === error);

  return (
    <div className="flex flex-col items-start gap-3">
      <Button
        type="button"
        variant="outline"
        onClick={run}
        disabled={test.pending}
        aria-label={t("testLabel", { name })}
      >
        {test.pending ? t("testing") : t("test")}
      </Button>
      <FormAlert message={test.message} error={test.error} />
      <div aria-live="polite" className="w-full">
        {result ? (
          result.ok ? (
            <Alert tone="success">
              <p>{t("testOk", { ms: result.latency_ms })}</p>
              <p className="mt-1 break-words">“{result.reply}”</p>
              <p className="mt-1 text-sm">
                {t("testUsage", {
                  input: result.input_tokens,
                  output: result.output_tokens,
                  cost: result.cost_usd,
                })}
              </p>
            </Alert>
          ) : (
            <Alert tone="danger">
              {known ? t(`errors.${known}`) : t("errors.unavailable")}
              {result.provider_code ? (
                <span className="font-mono text-sm" translate="no">
                  {" "}
                  ({result.provider_code})
                </span>
              ) : null}
            </Alert>
          )
        ) : null}
      </div>
    </div>
  );
}
