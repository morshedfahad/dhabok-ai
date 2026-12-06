import { PageHeader } from "@dhabok/ui/card";
import { ScrollRegion } from "@dhabok/ui/scroll-region";
import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getTranslations } from "next-intl/server";

import {
  LoadFailed,
  NoPermission,
  Pager,
  SearchForm,
  StatusBadge,
  pageNumber,
  queryText,
} from "@/components/list-tools";
import { StatusAction } from "@/components/status-action";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { AdminTenantView, Page } from "@/lib/types";

const PAGE_SIZE = 25;

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("orgs");
  return { title: t("title") };
}

export default async function OrganizationsPage({
  searchParams,
}: {
  searchParams: Promise<{ q?: string | string[]; page?: string | string[] }>;
}) {
  const params = await searchParams;
  const q = queryText(params.q);
  const page = pageNumber(params.page);
  const staff = await requireStaff("/organizations");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations();
  const format = await getFormatter();
  if (!can(staff, P.tenantsRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("orgs.title")} />
        <NoPermission />
      </div>
    );
  }
  const manage = can(staff, P.tenantsManage);
  const modules = can(staff, P.modulesRead);
  const credits = can(staff, P.billingRead);

  const query = new URLSearchParams({
    limit: String(PAGE_SIZE),
    offset: String((page - 1) * PAGE_SIZE),
  });
  if (q) query.set("q", q);
  const res = await apiGet<Page<AdminTenantView>>(`/admin/tenants?${query}`);

  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={t("orgs.title")} intro={t("orgs.intro")} />
      <SearchForm label={t("orgs.searchLabel")} value={q} />
      {!res.ok ? (
        <LoadFailed />
      ) : res.data.items.length === 0 ? (
        <p className="text-text-muted">{t("common.noResults")}</p>
      ) : (
        <>
          <h2 id="orgs-table" className="sr-only">
            {t("orgs.title")}
          </h2>
          <ScrollRegion labelledBy="orgs-table">
            <table className="w-full min-w-[44rem] text-left">
              <thead className="bg-surface-muted text-text-muted text-sm">
                <tr>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("orgs.name")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("common.status")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("orgs.members")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("orgs.workspaces")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("common.created")}
                  </th>
                  {manage ? (
                    <th scope="col" className="px-4 py-3 font-medium">
                      {t("orgs.actions")}
                    </th>
                  ) : null}
                </tr>
              </thead>
              <tbody>
                {res.data.items.map((o) => (
                  <tr key={o.id} className="border-border border-t align-top">
                    <td className="px-4 py-3">
                      <p className="font-medium">{o.name}</p>
                      <p className="text-text-muted font-mono text-sm" translate="no">
                        {o.slug}
                      </p>
                      {modules ? (
                        <Link
                          href={`/organizations/${o.id}/modules`}
                          aria-label={t("orgs.modulesLabel", { name: o.name })}
                          className="text-primary text-sm underline-offset-4 hover:underline"
                        >
                          {t("orgs.modules")}
                        </Link>
                      ) : null}
                      {credits ? (
                        <Link
                          href={`/organizations/${o.id}/credits`}
                          aria-label={t("orgs.creditsLabel", { name: o.name })}
                          className="text-primary ms-3 text-sm underline-offset-4 hover:underline"
                        >
                          {t("orgs.credits")}
                        </Link>
                      ) : null}
                    </td>
                    <td className="px-4 py-3">
                      <StatusBadge status={o.status} />
                    </td>
                    <td className="px-4 py-3 text-sm">{o.member_count}</td>
                    <td className="px-4 py-3 text-sm">{o.workspace_count}</td>
                    <td className="text-text-muted px-4 py-3 text-sm whitespace-nowrap">
                      {format.dateTime(new Date(o.created_at), { dateStyle: "medium" })}
                    </td>
                    {manage ? (
                      <td className="px-4 py-3">
                        {o.status === "active" ? (
                          <StatusAction
                            path={`/admin/tenants/${o.id}/status`}
                            status="suspended"
                            label={t("orgs.suspend")}
                            ariaLabel={t("orgs.suspendLabel", { name: o.name })}
                            warning={t("orgs.suspendConfirm", { name: o.name })}
                            danger
                          />
                        ) : (
                          <StatusAction
                            path={`/admin/tenants/${o.id}/status`}
                            status="active"
                            label={t("orgs.reactivate")}
                            ariaLabel={t("orgs.reactivateLabel", { name: o.name })}
                            warning={t("orgs.reactivateConfirm", { name: o.name })}
                          />
                        )}
                      </td>
                    ) : null}
                  </tr>
                ))}
              </tbody>
            </table>
          </ScrollRegion>
          <Pager page={page} total={res.data.total} pageSize={PAGE_SIZE} query={q} />
        </>
      )}
    </div>
  );
}
