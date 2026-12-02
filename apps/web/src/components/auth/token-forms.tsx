"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState, type FormEvent } from "react";

import { FormAlert } from "@/components/forms/form-alert";
import { formRaw, formString, useApiForm } from "@/components/forms/use-api-form";
import { Alert } from "@/components/ui/alert";
import { Button, buttonVariants } from "@/components/ui/button";
import { TextField } from "@/components/ui/field";
import { apiCall } from "@/lib/api-client";
import type { TenantView } from "@/lib/types";

/**
 * Email confirmation. The token is used only when the person presses the
 * button, so link scanners that open emails can't use it up.
 */
export function VerifyEmailForm({ token }: { token: string }) {
  const t = useTranslations("auth");
  const form = useApiForm();
  const [done, setDone] = useState(false);

  async function confirm() {
    const ok = await form.submit(() => apiCall("POST", "/auth/verify-email", { token }));
    if (ok) setDone(true);
  }

  if (done) {
    return (
      <Alert tone="success">
        <p>{t("verified")}</p>
        <Link href="/sign-in" className={buttonVariants({ size: "sm", className: "mt-3" })}>
          {t("signIn")}
        </Link>
      </Alert>
    );
  }
  return (
    <div className="flex flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      <Button onClick={confirm} disabled={form.pending}>
        {t("confirmEmail")}
      </Button>
    </div>
  );
}

export function ForgotPasswordForm() {
  const t = useTranslations("auth");
  const form = useApiForm();
  const [sent, setSent] = useState(false);

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const data = new FormData(event.currentTarget);
    const ok = await form.submit(() =>
      apiCall("POST", "/auth/password/forgot", { email: formString(data, "email") }),
    );
    if (ok) setSent(true);
  }

  if (sent) {
    return (
      <Alert tone="success">
        <p>{t("resetSent")}</p>
      </Alert>
    );
  }
  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      <TextField
        id="email"
        type="email"
        label={t("email")}
        autoComplete="email"
        inputMode="email"
        required
        error={form.fieldError("email")}
      />
      <Button type="submit" disabled={form.pending}>
        {t("sendResetLink")}
      </Button>
    </form>
  );
}

export function ResetPasswordForm({ token }: { token: string }) {
  const t = useTranslations("auth");
  const form = useApiForm();
  const [done, setDone] = useState(false);
  const [mismatch, setMismatch] = useState(false);

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const data = new FormData(event.currentTarget);
    const password = formRaw(data, "new_password");
    if (password !== formRaw(data, "confirm_password")) {
      setMismatch(true);
      return;
    }
    setMismatch(false);
    const ok = await form.submit(() =>
      apiCall("POST", "/auth/password/reset", { token, new_password: password }),
    );
    if (ok) setDone(true);
  }

  if (done) {
    return (
      <Alert tone="success">
        <p>{t("passwordChanged")}</p>
        <Link href="/sign-in" className={buttonVariants({ size: "sm", className: "mt-3" })}>
          {t("signIn")}
        </Link>
      </Alert>
    );
  }
  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      <TextField
        id="new_password"
        type="password"
        label={t("newPassword")}
        hint={t("passwordHint")}
        autoComplete="new-password"
        minLength={12}
        maxLength={128}
        required
        error={form.fieldError("new_password") ?? form.fieldError("password")}
      />
      <TextField
        id="confirm_password"
        type="password"
        label={t("confirmPassword")}
        autoComplete="new-password"
        required
        error={mismatch ? t("passwordMismatch") : undefined}
      />
      <Button type="submit" disabled={form.pending}>
        {t("setNewPassword")}
      </Button>
    </form>
  );
}

export function AcceptInvitationButton({ token }: { token: string }) {
  const t = useTranslations("auth");
  const router = useRouter();
  const form = useApiForm();

  async function accept() {
    const accepted = await form.submit(() =>
      apiCall<TenantView>("POST", "/invitations/accept", { token }),
    );
    if (accepted) {
      router.push(`/orgs/${accepted.data.id}`);
      router.refresh();
    }
  }

  return (
    <div className="flex flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      <Button onClick={accept} disabled={form.pending}>
        {t("acceptInvitation")}
      </Button>
    </div>
  );
}

export function SignOutButton({ className }: { className?: string }) {
  const t = useTranslations("auth");
  const router = useRouter();
  const [pending, setPending] = useState(false);

  async function signOut() {
    setPending(true);
    await apiCall("POST", "/auth/sign-out");
    router.push("/");
    router.refresh();
  }

  return (
    <Button variant="outline" size="sm" onClick={signOut} disabled={pending} className={className}>
      {t("signOut")}
    </Button>
  );
}
