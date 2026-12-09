"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState, type FormEvent } from "react";

import { FormAlert } from "@dhabok/ui/form-alert";
import { formRaw, formString, useApiForm } from "@dhabok/ui/use-api-form";
import { Alert } from "@dhabok/ui/alert";
import { Button } from "@dhabok/ui/button";
import { TextField } from "@dhabok/ui/field";
import { apiCall } from "@dhabok/ui/api-client";
import type { SessionView } from "@dhabok/ui/types";

import { twoStepUrl } from "@/lib/safe-next";

export function SignInForm({ next }: { next: string }) {
  const t = useTranslations("auth");
  const router = useRouter();
  const form = useApiForm();
  const [email, setEmail] = useState("");
  const [resent, setResent] = useState(false);

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const data = new FormData(event.currentTarget);
    const address = formString(data, "email");
    setEmail(address);
    setResent(false);
    const res = await form.submit(() =>
      apiCall<SessionView>("POST", "/auth/sign-in", {
        email: address,
        password: formRaw(data, "password"),
      }),
    );
    if (res) {
      router.replace(res.data.mfa_required ? twoStepUrl(next) : next);
      router.refresh();
    }
  }

  async function resend() {
    await apiCall("POST", "/auth/verify-email/resend", { email });
    setResent(true);
  }

  const unverified = form.error?.code === "email_not_verified";

  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
      {unverified ? (
        <Alert tone="info">
          <p>{t("unverified")}</p>
          {resent ? (
            <p className="mt-2 font-medium">{t("verificationResent")}</p>
          ) : (
            <Button variant="outline" size="sm" className="mt-3" onClick={resend}>
              {t("resendVerification")}
            </Button>
          )}
        </Alert>
      ) : (
        <FormAlert message={form.message} error={form.error} />
      )}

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
        autoComplete="current-password"
        required
      />
      <div className="flex justify-end">
        <Link
          href="/forgot-password"
          className="text-primary text-sm underline-offset-4 hover:underline"
        >
          {t("forgotLink")}
        </Link>
      </div>
      <Button type="submit" disabled={form.pending}>
        {form.pending ? t("signingIn") : t("signIn")}
      </Button>
    </form>
  );
}
