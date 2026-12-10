"use client";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";

/** Marks a contact message handled, or open again. */
export function RequestActions({ id, handled }: { id: string; handled: boolean }) {
  const t = useTranslations("support");
  const router = useRouter();
  const [pending, setPending] = useState(false);
  const [failed, setFailed] = useState(false);

  async function change() {
    setPending(true);
    setFailed(false);
    const res = await apiCall(
      "POST",
      `/admin/support-requests/${id}/${handled ? "open" : "handled"}`,
    );
    setPending(false);
    if (res.ok) router.refresh();
    else setFailed(true);
  }

  return (
    <div className="flex items-center gap-2">
      <Button
        size="sm"
        variant={handled ? "outline" : "primary"}
        disabled={pending}
        onClick={change}
      >
        {handled ? t("reopen") : t("markHandled")}
      </Button>
      {failed ? (
        <span role="alert" className="text-danger text-sm">
          {t("failed")}
        </span>
      ) : null}
    </div>
  );
}
