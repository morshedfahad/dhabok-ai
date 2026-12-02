import type { Metadata } from "next";
import { getFormatter, getTranslations } from "next-intl/server";

import { Alert } from "@/components/ui/alert";
import { ScrollRegion } from "@/components/ui/scroll-region";
import { apiGet, loadForPage } from "@/lib/server-api";
import type { EventView, MemberView } from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("orgs");
  return { title: t("tabAudit") };
}

export default async function AuditPage({ params }: { params: Promise<{ tenantId: string }> }) {
  const { tenantId } = await params;
  const t = await getTranslations("orgs");
  const format = await getFormatter();
  const here = `/orgs/${tenantId}/audit`;
  const [events, members] = await Promise.all([
    apiGet<EventView[]>(`/tenants/${tenantId}/audit-events`),
    loadForPage<MemberView[]>(`/tenants/${tenantId}/members`, here),
  ]);
  const who = new Map(members.ok ? members.data.map((m) => [m.user_id, m.display_name]) : []);

  return (
    <div className="flex flex-col gap-4">
      <h1 id="audit-title" className="text-xl font-semibold">
        {t("auditTitle")}
      </h1>
      <p className="text-text-muted max-w-prose">{t("auditIntro")}</p>
      {!events.ok ? (
        <Alert tone={events.error.status === 403 ? "info" : "danger"}>
          {events.error.status === 403 ? t("auditForbidden") : t("auditUnavailable")}
        </Alert>
      ) : events.data.length === 0 ? (
        <p className="text-text-muted">{t("auditEmpty")}</p>
      ) : (
        <ScrollRegion labelledBy="audit-title">
          <table className="w-full min-w-[36rem] text-left">
            <thead className="bg-surface-muted text-text-muted text-sm">
              <tr>
                <th scope="col" className="px-4 py-3 font-medium">
                  {t("when")}
                </th>
                <th scope="col" className="px-4 py-3 font-medium">
                  {t("who")}
                </th>
                <th scope="col" className="px-4 py-3 font-medium">
                  {t("what")}
                </th>
              </tr>
            </thead>
            <tbody>
              {events.data.map((e) => (
                <tr key={e.id} className="border-border border-t align-top text-sm">
                  <td className="px-4 py-3 whitespace-nowrap">
                    {format.dateTime(new Date(e.created_at), {
                      dateStyle: "medium",
                      timeStyle: "short",
                    })}
                  </td>
                  <td className="px-4 py-3">
                    {e.actor_user_id
                      ? (who.get(e.actor_user_id) ?? t("formerMember"))
                      : t("system")}
                  </td>
                  <td className="px-4 py-3">
                    <code className="bg-surface-muted rounded px-1.5 py-0.5">{e.action}</code>
                    <span className="text-text-muted"> · {e.target_type}</span>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </ScrollRegion>
      )}
    </div>
  );
}
