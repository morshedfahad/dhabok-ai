"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { formString, useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState, type FormEvent } from "react";

import { QrCode } from "@dhabok/ui/qr-code";
import { groupSecret } from "@dhabok/ui/secret";
import type { EnrollmentView, RecoveryCodesView } from "@/lib/types";

function useContinue(next: string) {
  const router = useRouter();
  return () => {
    router.replace(next);
    router.refresh();
  };
}

/** Code from the app (or a recovery code) for an account that has two-step set up. */
export function VerifyForm({ next }: { next: string }) {
  const t = useTranslations("twoStep");
  const form = useApiForm();
  const go = useContinue(next);

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const code = formString(new FormData(event.currentTarget), "code");
    if (await form.submit(() => apiCall("POST", "/auth/mfa/verify", { code }))) go();
  }

  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
      <p>{t("verifyIntro")}</p>
      <FormAlert message={form.message} error={form.error} />
      <TextField
        id="code"
        label={t("code")}
        hint={t("codeHint")}
        autoComplete="one-time-code"
        autoCapitalize="none"
        spellCheck={false}
        required
      />
      <Button type="submit" disabled={form.pending}>
        {form.pending ? t("verifying") : t("verify")}
      </Button>
    </form>
  );
}

/**
 * First-time setup: start, scan the QR code (or type the key), confirm the
 * first code, then save the recovery codes, which are shown only once.
 */
export function EnrollFlow({ next }: { next: string }) {
  const t = useTranslations("twoStep");
  const form = useApiForm();
  const go = useContinue(next);
  const [enrollment, setEnrollment] = useState<EnrollmentView | null>(null);
  const [codes, setCodes] = useState<string[] | null>(null);
  const [saved, setSaved] = useState(false);
  const [copied, setCopied] = useState(false);

  async function start() {
    const res = await form.submit(() => apiCall<EnrollmentView>("POST", "/auth/mfa/enroll"));
    if (res) setEnrollment(res.data);
  }

  async function confirm(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const code = formString(new FormData(event.currentTarget), "code");
    const res = await form.submit(() =>
      apiCall<RecoveryCodesView>("POST", "/auth/mfa/enroll/confirm", { code }),
    );
    if (res) setCodes(res.data.recovery_codes);
  }

  async function copy(list: string[]) {
    try {
      await navigator.clipboard.writeText(list.join("\n"));
      setCopied(true);
    } catch {
      setCopied(false);
    }
  }

  if (codes) {
    return (
      <div className="flex flex-col gap-4">
        <h2 className="text-lg font-semibold">{t("recoveryTitle")}</h2>
        <Alert tone="info">{t("recoveryIntro")}</Alert>
        <ul
          aria-label={t("recoveryList")}
          className="rounded-ui border-border bg-surface-muted grid grid-cols-1 gap-2 border p-4 font-mono text-base sm:grid-cols-2"
        >
          {codes.map((c) => (
            <li key={c} translate="no">
              {c}
            </li>
          ))}
        </ul>
        <div className="flex flex-wrap items-center gap-3">
          <Button variant="outline" size="sm" onClick={() => copy(codes)}>
            {t("copy")}
          </Button>
          {copied ? (
            <span role="status" className="text-success text-sm">
              {t("copied")}
            </span>
          ) : null}
        </div>
        <label className="flex items-start gap-3 text-sm">
          <input
            type="checkbox"
            checked={saved}
            onChange={(e) => setSaved(e.target.checked)}
            className="mt-0.5 size-5 shrink-0"
          />
          {t("saved")}
        </label>
        <Button onClick={go} disabled={!saved}>
          {t("continue")}
        </Button>
      </div>
    );
  }

  if (enrollment) {
    return (
      <form onSubmit={confirm} noValidate className="flex flex-col gap-4">
        <p>{t("scan")}</p>
        <div className="flex justify-center">
          <QrCode value={enrollment.otpauth_uri} label={t("qrLabel")} />
        </div>
        <div className="flex flex-col gap-1">
          <p className="text-text-muted text-sm">{t("manualKey")}</p>
          <p
            data-testid="mfa-secret"
            translate="no"
            className="font-mono text-base tracking-wide break-all"
          >
            {groupSecret(enrollment.secret)}
          </p>
        </div>
        <FormAlert message={form.message} error={form.error} />
        <TextField
          id="code"
          label={t("confirmCode")}
          inputMode="numeric"
          autoComplete="one-time-code"
          pattern="[0-9]*"
          maxLength={6}
          required
        />
        <Button type="submit" disabled={form.pending}>
          {form.pending ? t("confirming") : t("confirm")}
        </Button>
      </form>
    );
  }

  return (
    <div className="flex flex-col gap-4">
      <p>{t("setupIntro")}</p>
      <FormAlert message={form.message} error={form.error} />
      <Button onClick={start} disabled={form.pending}>
        {form.pending ? t("starting") : t("start")}
      </Button>
    </div>
  );
}
