import { buttonVariants } from "@dhabok/ui/button";
import { PageHeader } from "@dhabok/ui/card";
import { ScrollRegion } from "@dhabok/ui/scroll-region";
import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getTranslations } from "next-intl/server";

import { LoadFailed, NoPermission } from "@/components/list-tools";
import { actionKey, detailsText } from "@/lib/audit";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { AuditEventView } from "@/lib/types";

const PAGE_SIZE = 50;
const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("audit");
  return { title: t("title") };
}

export default async function AuditPage({
  searchParams,
}: {
  searchParams: Promise<{ before?: string | string[] }>;
}) {
  const raw = (await searchParams).before;
  const before = typeof raw === "string" && UUID.test(raw) ? raw : null;
  const staff = await requireStaff("/audit");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("audit");
  const format = await getFormatter();
  if (!can(staff, P.auditRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }

  const query = new URLSearchParams({ limit: String(PAGE_SIZE) });
  if (before) query.set("before", before);
  const res = await apiGet<AuditEventView[]>(`/admin/audit-events?${query}`);
  const action = (a: string) => {
    const key = `actions.${actionKey(a)}` as "actions.admin_user_status_changed";
    return t.has(key) ? t(key) : a;
  };
  const last = res.ok ? res.data.at(-1) : undefined;
  const link = buttonVariants({ variant: "outline", size: "sm" });

  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={t("title")} intro={t("intro")} />
      {!res.ok ? (
        <LoadFailed />
      ) : res.data.length === 0 ? (
        <p className="text-text-muted">{t("empty")}</p>
      ) : (
        <>
          <h2 id="audit-table" className="sr-only">
            {t("title")}
          </h2>
          <ScrollRegion labelledBy="audit-table">
            <table className="w-full min-w-[56rem] text-left">
              <thead className="bg-surface-muted text-text-muted text-sm">
                <tr>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("when")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("who")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("action")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("target")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("details")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("reference")}
                  </th>
                </tr>
              </thead>
              <tbody>
                {res.data.map((e) => (
                  <tr key={e.id} className="border-border border-t align-top text-sm">
                    <td className="px-4 py-3 whitespace-nowrap">
                      {format.dateTime(new Date(e.created_at), {
                        dateStyle: "medium",
                        timeStyle: "medium",
                      })}
                    </td>
                    <td className="px-4 py-3 break-all">
                      {e.actor_email ?? (e.actor_label === "cli" ? t("cli") : e.actor_label)}
                    </td>
                    <td className="px-4 py-3">{action(e.action)}</td>
                    <td className="px-4 py-3">
                      {e.target_type === "user" && e.target_id ? (
                        <Link
                          href={`/users/${e.target_id}`}
                          className="text-primary underline-offset-4 hover:underline"
                        >
                          {e.target_type}
                        </Link>
                      ) : (
                        (e.target_type ?? "—")
                      )}
                    </td>
                    <td className="px-4 py-3 font-mono text-xs break-all" translate="no">
                      {detailsText(e.details) || "—"}
                    </td>
                    <td
                      className="text-text-muted px-4 py-3 font-mono text-xs break-all"
                      translate="no"
                    >
                      {e.request_id ?? "—"}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </ScrollRegion>
          <nav aria-label={t("title")} className="flex flex-wrap gap-3">
            {before ? (
              <Link href="/audit" className={link}>
                {t("newest")}
              </Link>
            ) : null}
            {res.data.length === PAGE_SIZE && last ? (
              <Link href={`/audit?before=${last.id}`} className={link}>
                {t("older")}
              </Link>
            ) : null}
          </nav>
        </>
      )}
    </div>
  );
}
