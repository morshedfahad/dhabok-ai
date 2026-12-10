"use client";

import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { cn } from "@dhabok/ui/cn";
import type { NotificationView } from "@/lib/types";

/** Only paths inside the site are followed. */
export function safeLink(link: string): string {
  return /^\/orgs\/[\w/-]+$/.test(link) ? link : "/";
}

/** The person's notifications: open one (marks it read), or mark all read. */
export function NotificationList({
  items,
  when,
}: {
  items: NotificationView[];
  /** Formatted times, by id. */
  when: Record<string, string>;
}) {
  const t = useTranslations("notifications");
  const router = useRouter();
  const [pending, setPending] = useState(false);
  const unread = items.some((n) => !n.read_at);

  async function open(n: NotificationView) {
    if (!n.read_at) await apiCall("POST", "/notifications/read", { ids: [n.id] });
    router.push(safeLink(n.link));
  }

  async function readAll() {
    setPending(true);
    await apiCall("POST", "/notifications/read", {});
    setPending(false);
    router.refresh();
  }

  return (
    <div className="flex flex-col gap-3">
      {unread ? (
        <div>
          <Button variant="outline" size="sm" disabled={pending} onClick={readAll}>
            {t("readAll")}
          </Button>
        </div>
      ) : null}
      <ul className="rounded-ui border-border bg-surface divide-border divide-y border">
        {items.map((n) => (
          <li key={n.id}>
            <button
              type="button"
              onClick={() => void open(n)}
              className={cn(
                "hover:bg-surface-muted flex w-full items-start gap-3 p-4 text-left",
                !n.read_at && "bg-surface-muted/50",
              )}
            >
              <span
                aria-hidden="true"
                className={cn(
                  "mt-1.5 size-2.5 shrink-0 rounded-full",
                  n.read_at ? "bg-transparent" : "bg-primary",
                )}
              />
              <span className="flex min-w-0 flex-1 flex-col gap-1">
                <span className={cn("text-sm", !n.read_at && "font-semibold")}>
                  {t(`kind.${n.kind}`)}
                  {n.read_at ? null : <span className="sr-only"> ({t("unread")})</span>}
                </span>
                <span className="line-clamp-2 break-words">{n.title}</span>
                <span className="text-text-muted text-sm">
                  {n.tenant_name} · {when[n.id]}
                </span>
              </span>
            </button>
          </li>
        ))}
      </ul>
    </div>
  );
}

/** Email on or off. */
export function EmailSwitch({ on }: { on: boolean }) {
  const t = useTranslations("notifications");
  const [value, setValue] = useState(on);
  const [failed, setFailed] = useState(false);

  async function change(next: boolean) {
    setValue(next);
    setFailed(false);
    const res = await apiCall<{ email: boolean }>("PUT", "/notifications/settings", {
      email: next,
    });
    if (res.ok && res.data) setValue(res.data.email);
    else {
      setValue(!next);
      setFailed(true);
    }
  }

  return (
    <div className="flex flex-col gap-1">
      <label className="flex min-h-11 items-center gap-3">
        <input
          type="checkbox"
          className="size-5"
          checked={value}
          onChange={(e) => void change(e.target.checked)}
        />
        <span>{t("email")}</span>
      </label>
      <p className="text-text-muted text-sm">{t("emailHint")}</p>
      {failed ? (
        <p role="alert" className="text-danger text-sm">
          {t("failed")}
        </p>
      ) : null}
    </div>
  );
}
