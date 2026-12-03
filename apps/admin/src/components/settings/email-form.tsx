"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { SelectField, TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { formRaw, formString, useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { StatusAction } from "@/components/status-action";
import { adminFieldCodes } from "@/lib/field-codes";
import type { EmailSettingsView, TestEmailResult } from "@/lib/types";

/**
 * The SMTP server for all outgoing email. The saved password is never shown:
 * leave the field empty to keep it.
 */
export function EmailForm({ email, canManage }: { email: EmailSettingsView; canManage: boolean }) {
  const t = useTranslations("settings");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const test = useApiForm();
  const [saved, setSaved] = useState(false);
  const [result, setResult] = useState<TestEmailResult | null>(null);

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    setResult(null);
    const element = event.currentTarget;
    const data = new FormData(element);
    const password = formRaw(data, "password");
    const ok = await form.submit(() =>
      apiCall("PUT", "/admin/settings/email", {
        host: formString(data, "host"),
        port: Number(formString(data, "port")) || 0,
        security: formString(data, "security"),
        username: formString(data, "username") || null,
        password: password === "" ? null : password,
        remove_password: data.get("remove_password") === "on",
        from: formString(data, "from"),
      }),
    );
    if (ok) {
      setSaved(true);
      element.reset();
      router.refresh();
    }
  }

  async function sendTest() {
    setResult(null);
    const res = await test.submit(() =>
      apiCall<TestEmailResult>("POST", "/admin/settings/email/test"),
    );
    if (res?.data) setResult(res.data);
  }

  const fromAdmin = email.source === "admin";

  return (
    <div className="flex flex-col gap-6">
      <Alert tone="info">{fromAdmin ? t("sourceAdmin") : t("sourceEnvironment")}</Alert>
      <form onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
        <FormAlert message={form.message} error={form.error} />
        {saved ? <Alert tone="success">{t("emailSaved")}</Alert> : null}
        <fieldset disabled={!canManage} className="grid gap-4 sm:grid-cols-2">
          <TextField
            id="host"
            label={t("host")}
            defaultValue={email.host}
            autoComplete="off"
            spellCheck={false}
            required
            error={form.fieldError("host")}
          />
          <TextField
            id="port"
            label={t("port")}
            type="number"
            inputMode="numeric"
            min={1}
            max={65535}
            defaultValue={email.port}
            required
            error={form.fieldError("port")}
          />
          <SelectField
            id="security"
            label={t("security")}
            defaultValue={email.security}
            hint={email.allow_insecure ? undefined : t("securityHint")}
            error={form.fieldError("security")}
          >
            <option value="starttls">{t("securityStarttls")}</option>
            <option value="tls">{t("securityTls")}</option>
            {email.allow_insecure || email.security === "none" ? (
              <option value="none">{t("securityNone")}</option>
            ) : null}
          </SelectField>
          <TextField
            id="from"
            label={t("from")}
            hint={t("fromHint")}
            defaultValue={email.from}
            autoComplete="off"
            spellCheck={false}
            required
            error={form.fieldError("from")}
          />
          <TextField
            id="username"
            label={t("username")}
            defaultValue={email.username ?? ""}
            autoComplete="off"
            spellCheck={false}
            error={form.fieldError("username")}
          />
          <TextField
            id="password"
            type="password"
            label={t("password")}
            hint={email.password_set ? t("passwordKept") : t("passwordNone")}
            autoComplete="new-password"
            error={form.fieldError("password")}
          />
          {email.password_set ? (
            <label className="flex items-center gap-2 text-sm sm:col-span-2">
              <input
                type="checkbox"
                name="remove_password"
                className="size-4 accent-[var(--color-primary)]"
              />
              {t("removePassword")}
            </label>
          ) : null}
        </fieldset>
        {canManage ? (
          <div>
            <Button type="submit" disabled={form.pending}>
              {form.pending ? t("saving") : t("saveEmail")}
            </Button>
          </div>
        ) : null}
      </form>

      {canManage ? (
        <section aria-labelledby="test-email" className="flex flex-col items-start gap-3">
          <h3 id="test-email" className="font-semibold">
            {t("testTitle")}
          </h3>
          <p className="text-text-muted text-sm">{t("testIntro")}</p>
          <FormAlert message={test.message} error={test.error} />
          {result ? (
            result.delivered ? (
              <Alert tone="success">{t("testSent", { to: result.to })}</Alert>
            ) : (
              <Alert tone="danger">
                {result.reason === "settings_unusable" ? t("testUnusable") : t("testFailed")}
              </Alert>
            )
          ) : null}
          <Button variant="outline" onClick={sendTest} disabled={test.pending}>
            {test.pending ? t("testSending") : t("testSend")}
          </Button>
        </section>
      ) : null}

      {canManage && fromAdmin ? (
        <section aria-labelledby="reset-email" className="flex flex-col items-start gap-3">
          <h3 id="reset-email" className="font-semibold">
            {t("resetTitle")}
          </h3>
          <StatusAction
            method="DELETE"
            path="/admin/settings/email"
            label={t("reset")}
            warning={t("resetConfirm")}
            danger
          />
        </section>
      ) : null}
    </div>
  );
}
