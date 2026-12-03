import { PageHeader } from "@dhabok/ui/card";
import { pickText } from "@dhabok/ui/localized";
import { ScrollRegion } from "@dhabok/ui/scroll-region";
import type { Metadata } from "next";
import Link from "next/link";
import { getLocale, getTranslations } from "next-intl/server";

import { LoadFailed, NoPermission } from "@/components/list-tools";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { AdminModuleView, BundleView } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("bundles");
  return { title: t("title") };
}

export default async function BundlesPage() {
  const staff = await requireStaff("/bundles");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("bundles");
  if (!can(staff, P.modulesRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }
  const [res, mods] = await Promise.all([
    apiGet<BundleView[]>("/admin/bundles"),
    apiGet<AdminModuleView[]>("/admin/modules"),
  ]);
  if (!res.ok || !mods.ok) return <LoadFailed />;
  const locale = await getLocale();
  const canManage = can(staff, P.modulesManage);
  const moduleName = (key: string) =>
    pickText(mods.data.find((m) => m.key === key)?.name, locale) || key;

  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={t("title")} intro={t("intro")} />
      {canManage ? (
        <div>
          <Link
            href="/bundles/new"
            className="rounded-ui bg-primary text-primary-fg hover:bg-primary-hover inline-flex h-11 items-center px-4 text-sm font-medium"
          >
            {t("new")}
          </Link>
        </div>
      ) : null}
      {res.data.length === 0 ? (
        <p className="text-text-muted">{t("empty")}</p>
      ) : (
        <>
          <h2 id="bundles-table" className="sr-only">
            {t("title")}
          </h2>
          <ScrollRegion labelledBy="bundles-table">
            <table className="w-full min-w-[44rem] text-left">
              <thead className="bg-surface-muted text-text-muted text-sm">
                <tr>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("bundle")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("modules")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("status")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("orgCount")}
                  </th>
                </tr>
              </thead>
              <tbody>
                {res.data.map((b) => {
                  const name = pickText(b.name, locale);
                  return (
                    <tr key={b.id} className="border-border border-t align-top">
                      <td className="px-4 py-3">
                        <Link
                          href={`/bundles/${b.id}`}
                          className="text-primary font-medium underline-offset-4 hover:underline"
                        >
                          {name}
                        </Link>
                        <p className="text-text-muted font-mono text-sm" translate="no">
                          {b.key}
                        </p>
                      </td>
                      <td className="px-4 py-3 text-sm">
                        {b.modules.length === 0
                          ? t("noModules")
                          : b.modules.map(moduleName).join(", ")}
                      </td>
                      <td className="px-4 py-3 text-sm">
                        <span className="flex flex-wrap gap-1.5">
                          <span className="rounded-ui bg-surface-muted px-2 py-0.5">
                            {t(`statuses.${b.status}`)}
                          </span>
                          {b.is_default ? (
                            <span className="rounded-ui bg-success-bg text-success px-2 py-0.5">
                              {t("defaultBadge")}
                            </span>
                          ) : null}
                        </span>
                      </td>
                      <td className="px-4 py-3 text-sm">{b.tenant_count}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </ScrollRegion>
        </>
      )}
    </div>
  );
}
