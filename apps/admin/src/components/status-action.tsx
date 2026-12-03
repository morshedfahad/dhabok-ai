"use client";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useId, useState } from "react";

/**
 * A change that asks first: the button opens a short confirmation with what
 * will happen, then sends the request (by default POST `{ status }`) and
 * reloads the page data.
 */
export function StatusAction({
  method = "POST",
  path,
  status,
  label,
  ariaLabel,
  warning,
  danger = false,
}: {
  method?: "POST" | "PUT" | "DELETE";
  /** API path, for example `/admin/users/<id>/status`. */
  path: string;
  /** The status to set; leave out to send no body. */
  status?: string;
  label: string;
  ariaLabel?: string;
  /** What will happen, shown before the change is made. */
  warning: string;
  danger?: boolean;
}) {
  const t = useTranslations("common");
  const router = useRouter();
  const form = useApiForm();
  const [asking, setAsking] = useState(false);
  const warningId = useId();

  async function apply() {
    const ok = await form.submit(() =>
      apiCall(method, path, status === undefined ? undefined : { status }),
    );
    if (ok) {
      setAsking(false);
      router.refresh();
    }
  }

  if (!asking) {
    return (
      <div className="flex flex-col items-start gap-2">
        <FormAlert message={form.message} error={form.error} />
        <Button
          variant="outline"
          size="sm"
          aria-label={ariaLabel}
          onClick={() => setAsking(true)}
          className={danger ? "text-danger" : undefined}
        >
          {label}
        </Button>
      </div>
    );
  }

  return (
    <div
      role="group"
      aria-describedby={warningId}
      className="rounded-ui border-border flex max-w-sm flex-col gap-3 border p-3"
    >
      <p id={warningId} className="text-sm">
        {warning}
      </p>
      <FormAlert message={form.message} error={form.error} />
      <div className="flex flex-wrap gap-2">
        <Button size="sm" onClick={apply} disabled={form.pending}>
          {label}
        </Button>
        <Button variant="ghost" size="sm" onClick={() => setAsking(false)}>
          {t("cancel")}
        </Button>
      </div>
    </div>
  );
}
