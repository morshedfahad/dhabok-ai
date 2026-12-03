"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { formRaw, formString, useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import type { FormEvent } from "react";

/** Email and password. Two-step verification follows on its own page. */
export function SignInForm({ next }: { next: string }) {
  const t = useTranslations("auth");
  const router = useRouter();
  const form = useApiForm();

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const data = new FormData(event.currentTarget);
    const ok = await form.submit(() =>
      apiCall("POST", "/auth/sign-in", {
        email: formString(data, "email"),
        password: formRaw(data, "password"),
      }),
    );
    if (ok) {
      router.replace(next);
      router.refresh();
    }
  }

  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
      {form.error?.code === "email_not_verified" ? (
        <Alert tone="info">{t("unverified")}</Alert>
      ) : (
        <FormAlert message={form.message} error={form.error} />
      )}
      <TextField
        id="email"
        type="email"
        label={t("email")}
        autoComplete="username"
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
      <Button type="submit" disabled={form.pending}>
        {form.pending ? t("signingIn") : t("signIn")}
      </Button>
    </form>
  );
}
