"use client";

import { useLocale, useTranslations } from "next-intl";
import { useState, type FormEvent } from "react";

import { FormAlert } from "@dhabok/ui/form-alert";
import { formRaw, formString, useApiForm } from "@dhabok/ui/use-api-form";
import { Alert } from "@dhabok/ui/alert";
import { Button } from "@dhabok/ui/button";
import { TextField } from "@dhabok/ui/field";
import { apiCall } from "@dhabok/ui/api-client";

/** `invitationToken` comes from the invitation link, for invitation-only sign-up. */
export function SignUpForm({ invitationToken }: { invitationToken: string | null }) {
  const t = useTranslations("auth");
  const locale = useLocale();
  const form = useApiForm();
  const [sentTo, setSentTo] = useState<string | null>(null);
  const [resent, setResent] = useState(false);

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const data = new FormData(event.currentTarget);
    const email = formString(data, "email");
    const ok = await form.submit(() =>
      apiCall("POST", "/auth/sign-up", {
        display_name: formString(data, "display_name"),
        email,
        password: formRaw(data, "password"),
        locale,
        ...(invitationToken ? { invitation_token: invitationToken } : {}),
      }),
    );
    if (ok) setSentTo(email);
  }

  async function resend() {
    if (!sentTo) return;
    await apiCall("POST", "/auth/verify-email/resend", { email: sentTo });
    setResent(true);
  }

  if (sentTo) {
    return (
      <Alert tone="success">
        <p className="font-medium">{t("checkEmailTitle")}</p>
        <p className="mt-1">{t("checkEmailBody", { email: sentTo })}</p>
        {resent ? (
          <p className="mt-2 font-medium">{t("verificationResent")}</p>
        ) : (
          <Button variant="outline" size="sm" className="mt-3" onClick={resend}>
            {t("resendVerification")}
          </Button>
        )}
      </Alert>
    );
  }

  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      <TextField
        id="display_name"
        label={t("displayName")}
        autoComplete="name"
        maxLength={100}
        required
        error={form.fieldError("display_name")}
      />
      <TextField
        id="email"
        type="email"
        label={t("email")}
        autoComplete="email"
        inputMode="email"
        required
        error={form.fieldError("email")}
      />
      <TextField
        id="password"
        type="password"
        label={t("password")}
        hint={t("passwordHint")}
        autoComplete="new-password"
        minLength={12}
        maxLength={128}
        required
        error={form.fieldError("password")}
      />
      <Button type="submit" disabled={form.pending}>
        {form.pending ? t("creatingAccount") : t("createAccount")}
      </Button>
    </form>
  );
}
