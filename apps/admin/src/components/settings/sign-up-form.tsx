"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

const modes = ["open", "invite_only"] as const;

/**
 * Who may create an account (anyone, or only people with an invitation), and
 * whether people may sign in with a code sent by email.
 */
export function SignUpForm({
  mode,
  emailCode,
  canManage,
}: {
  mode: string;
  emailCode: boolean;
  canManage: boolean;
}) {
  const t = useTranslations("settings");
  const router = useRouter();
  const form = useApiForm();
  const [saved, setSaved] = useState(false);

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const data = new FormData(event.currentTarget);
    const ok = await form.submit(() =>
      apiCall("PUT", "/admin/settings/sign-up", {
        mode: data.get("mode"),
        email_code: data.get("email-code") === "on",
      }),
    );
    if (ok) {
      setSaved(true);
      router.refresh();
    }
  }

  return (
    <form onSubmit={onSubmit} className="flex flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      {saved ? <Alert tone="success">{t("saved")}</Alert> : null}
      <fieldset disabled={!canManage} className="flex flex-col gap-3">
        <legend className="sr-only">{t("signUp")}</legend>
        {modes.map((m) => (
          <label key={m} className="flex items-start gap-3">
            <input
              type="radio"
              name="mode"
              value={m}
              defaultChecked={mode === m}
              className="mt-1 size-4 accent-[var(--color-primary)]"
            />
            <span className="flex flex-col">
              <span className="font-medium">{t(`signUpModes.${m}`)}</span>
              <span className="text-text-muted text-sm">{t(`signUpHints.${m}`)}</span>
            </span>
          </label>
        ))}
        <label className="mt-2 flex items-start gap-3">
          <input
            type="checkbox"
            name="email-code"
            defaultChecked={emailCode}
            className="mt-1 size-4 accent-[var(--color-primary)]"
          />
          <span className="flex flex-col">
            <span className="font-medium">{t("emailCode")}</span>
            <span className="text-text-muted text-sm">{t("emailCodeHint")}</span>
          </span>
        </label>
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
