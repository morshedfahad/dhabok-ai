import { Card } from "@dhabok/ui/card";
import type { Metadata } from "next";
import { getFormatter, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { EmailSwitch, NotificationList } from "@/components/notifications/notification-list";
import { apiGet, requireSession } from "@/lib/server-api";
import type { NotificationList as List } from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("notifications");
  return { title: t("title") };
}

export default async function NotificationsPage() {
  await requireSession("/notifications");
  const t = await getTranslations("notifications");
  const te = await getTranslations("errors");
  const format = await getFormatter();
  const [list, settings] = await Promise.all([
    apiGet<List>("/notifications?limit=100"),
    apiGet<{ email: boolean }>("/notifications/settings"),
  ]);
  const when = list.ok
    ? Object.fromEntries(
        list.data.items.map((n) => [
          n.id,
          format.dateTime(new Date(n.created_at), { dateStyle: "medium", timeStyle: "short" }),
        ]),
      )
    : {};

  return (
    <div className="flex flex-col gap-6">
      <header className="flex flex-col gap-2">
        <h1 className="text-2xl font-semibold tracking-tight md:text-3xl">{t("title")}</h1>
        <p className="text-text-muted max-w-prose">{t("intro")}</p>
      </header>
      {!list.ok ? (
        <Alert tone="danger">{te("generic")}</Alert>
      ) : list.data.items.length === 0 ? (
        <p className="text-text-muted">{t("empty")}</p>
      ) : (
        <NotificationList items={list.data.items} when={when} />
      )}
      {settings.ok ? (
        <Card>
          <EmailSwitch on={settings.data.email} />
        </Card>
      ) : null}
    </div>
  );
}
