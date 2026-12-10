import { Card, PageHeader } from "@dhabok/ui/card";
import type { Metadata } from "next";
import { getFormatter, getTranslations } from "next-intl/server";

import { RequestActions } from "@/components/help/request-actions";
import { LoadFailed, NoPermission } from "@/components/list-tools";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { SupportRequest } from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("support");
  return { title: t("title") };
}

const TOPICS = ["account", "billing", "agents", "bug", "feedback", "other"] as const;
const isTopic = (s: string): s is (typeof TOPICS)[number] =>
  (TOPICS as readonly string[]).includes(s);

export default async function SupportPage() {
  const staff = await requireStaff("/support");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("support");
  const format = await getFormatter();
  if (!can(staff, P.usersRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }
  const res = await apiGet<SupportRequest[]>("/admin/support-requests");
  if (!res.ok) return <LoadFailed />;
  const open = res.data.filter((r) => r.status === "open").length;

  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={t("title")} intro={t("intro")} />
      <p role="status" className="font-medium">
        {t("openCount", { n: open })}
      </p>
      {res.data.length === 0 ? (
        <p className="text-text-muted">{t("empty")}</p>
      ) : (
        <ul className="flex flex-col gap-4">
          {res.data.map((r) => (
            <li key={r.id}>
              <Card className="flex flex-col gap-3">
                <div className="flex flex-wrap items-start justify-between gap-2">
                  <div className="min-w-0">
                    <p className="font-semibold break-words">
                      {r.name}{" "}
                      <a
                        href={`mailto:${r.email}`}
                        className="text-primary font-normal break-all underline underline-offset-4"
                      >
                        {r.email}
                      </a>
                    </p>
                    <p className="text-text-muted text-sm">
                      {isTopic(r.topic) ? t(`topics.${r.topic}`) : r.topic} ·{" "}
                      {format.dateTime(new Date(r.created_at), {
                        dateStyle: "medium",
                        timeStyle: "short",
                      })}
                      {r.user_id ? ` · ${t("signedIn")}` : ""}
                    </p>
                  </div>
                  <span
                    className={
                      r.status === "open"
                        ? "bg-primary text-primary-fg rounded-full px-2.5 py-1 text-xs font-medium"
                        : "bg-success-bg text-success rounded-full px-2.5 py-1 text-xs font-medium"
                    }
                  >
                    {t(`status.${r.status}`)}
                  </span>
                </div>
                <p className="break-words whitespace-pre-line">{r.message}</p>
                {r.status === "handled" && r.handled_by_name ? (
                  <p className="text-text-muted text-sm">
                    {t("handledBy", { name: r.handled_by_name })}
                  </p>
                ) : null}
                <RequestActions id={r.id} handled={r.status === "handled"} />
              </Card>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
