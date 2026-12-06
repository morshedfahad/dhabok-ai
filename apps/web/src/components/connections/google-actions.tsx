"use client";

import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";

/** Only Google's own HTTPS consent page is followed. */
export function safeConsentUrl(url: string): string | null {
  try {
    const parsed = new URL(url);
    return parsed.protocol === "https:" ? parsed.toString() : null;
  } catch {
    return null;
  }
}

/** Connect (or connect again) and disconnect the organization's Google account. */
export function GoogleActions({ tenantId, connected }: { tenantId: string; connected: boolean }) {
  const t = useTranslations("connections");
  const router = useRouter();
  const form = useApiForm();
  const [leaving, setLeaving] = useState(false);
  const [broken, setBroken] = useState(false);
  const path = `/tenants/${tenantId}/connections/google`;

  async function connect() {
    setBroken(false);
    const res = await form.submit(() => apiCall<{ url: string }>("POST", path));
    if (!res) return;
    const to = safeConsentUrl(res.data.url);
    if (!to) {
      setBroken(true);
      return;
    }
    setLeaving(true);
    window.location.assign(to);
  }

  async function disconnect() {
    if (!window.confirm(t("disconnectConfirm"))) return;
    const res = await form.submit(() => apiCall("DELETE", path));
    if (res) router.refresh();
  }

  const conflict =
    form.error?.code === "conflict" && form.error.details?.reason === "google_not_configured";

  return (
    <div className="flex flex-col items-start gap-3">
      <FormAlert
        message={conflict ? t("notAvailable") : broken ? t("failed") : form.message}
        error={conflict || broken ? null : form.error}
      />
      <div className="flex flex-wrap gap-2">
        <Button onClick={connect} disabled={form.pending || leaving}>
          {leaving ? t("leaving") : connected ? t("reconnect") : t("connect")}
        </Button>
        {connected ? (
          <Button variant="outline" onClick={disconnect} disabled={form.pending || leaving}>
            {t("disconnect")}
          </Button>
        ) : null}
      </div>
    </div>
  );
}
