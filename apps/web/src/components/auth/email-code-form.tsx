"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import type { SessionView } from "@dhabok/ui/types";
import { formString, useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useLocale, useTranslations } from "next-intl";
import { useState, type FormEvent } from "react";

import { twoStepUrl } from "@/lib/safe-next";
import { invitationToken } from "@/lib/site-config";

/**
 * Sign in with a code sent by email: first the address, then the 6 digits.
 * Hidden behind a button so the password form stays the default.
 */
export function EmailCodeForm({ next }: { next: string }) {
  const t = useTranslations("auth");
  const locale = useLocale();
  const router = useRouter();
  const form = useApiForm();
  const [open, setOpen] = useState(false);
  const [email, setEmail] = useState<string | null>(null);
  const [resent, setResent] = useState(false);

  async function send(address: string) {
    return form.submit(() =>
      apiCall("POST", "/auth/email-code", {
        email: address,
        locale,
        invitation_token: invitationToken(next),
      }),
    );
  }

  async function onEmail(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const address = formString(new FormData(event.currentTarget), "code-email");
    if (await send(address)) setEmail(address);
  }

  async function onCode(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!email) return;
    const code = formString(new FormData(event.currentTarget), "email-code");
    const res = await form.submit(() =>
      apiCall<SessionView>("POST", "/auth/email-code/sign-in", { email, code }),
    );
    if (res) {
      router.replace(res.data.mfa_required ? twoStepUrl(next) : next);
      router.refresh();
    }
  }

  async function resend() {
    if (!email) return;
    setResent(false);
    if (await send(email)) setResent(true);
  }

  if (!open) {
    return (
      <Button variant="outline" className="w-full" onClick={() => setOpen(true)}>
        {t("emailMeACode")}
      </Button>
    );
  }

  const wrongCode = form.error?.code === "invalid_credentials";

  if (email) {
    return (
      <form onSubmit={onCode} noValidate className="flex flex-col gap-4">
        <Alert tone="info">{t("codeSent", { email })}</Alert>
        {wrongCode ? (
          <Alert tone="danger">{t("codeWrong")}</Alert>
        ) : (
          <FormAlert message={form.message} error={form.error} />
        )}
        {resent ? <p className="text-success text-sm">{t("codeResent")}</p> : null}
        <TextField
          id="email-code"
          label={t("codeLabel")}
          inputMode="numeric"
          autoComplete="one-time-code"
          pattern="[0-9]*"
          maxLength={6}
          required
        />
        <Button type="submit" disabled={form.pending}>
          {form.pending ? t("signingIn") : t("signIn")}
        </Button>
        <div className="flex flex-wrap justify-between gap-3 text-sm">
          <Button variant="ghost" size="sm" onClick={resend} disabled={form.pending}>
            {t("codeResend")}
          </Button>
          <Button
            variant="ghost"
            size="sm"
            onClick={() => {
              setEmail(null);
              setResent(false);
            }}
          >
            {t("codeOtherEmail")}
          </Button>
        </div>
      </form>
    );
  }

  return (
    <form onSubmit={onEmail} noValidate className="flex flex-col gap-4">
      <p className="text-text-muted text-sm">{t("codeIntro")}</p>
      <FormAlert message={form.message} error={form.error} />
      <TextField
        id="code-email"
        type="email"
        label={t("email")}
        autoComplete="email"
        inputMode="email"
        required
        error={form.fieldError("email")}
      />
      <Button type="submit" disabled={form.pending}>
        {form.pending ? t("codeSending") : t("codeSend")}
      </Button>
    </form>
  );
}
