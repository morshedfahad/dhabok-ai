import { Card, PageHeader } from "@dhabok/ui/card";
import { pickText } from "@dhabok/ui/localized";
import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getLocale, getTranslations } from "next-intl/server";

import { LoadFailed, NoPermission } from "@/components/list-tools";
import { GrantForm } from "@/components/modules/grant-form";
import { StatusAction } from "@/components/status-action";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { AdminModuleView, BundleView, TenantModulesView } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("orgModules");
  return { title: t("title") };
}

export default async function OrganizationModulesPage({
  params,
}: {
  params: Promise<{ tenantId: string }>;
}) {
  const { tenantId } = await params;
  const staff = await requireStaff(`/organizations/${tenantId}/modules`);
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("orgModules");
  if (!can(staff, P.tenantsRead) || !can(staff, P.modulesRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }
  const id = encodeURIComponent(tenantId);
  const [res, mods, bundles] = await Promise.all([
    apiGet<TenantModulesView>(`/admin/tenants/${id}/modules`),
    apiGet<AdminModuleView[]>("/admin/modules"),
    apiGet<BundleView[]>("/admin/bundles"),
  ]);
  if (!res.ok || !mods.ok || !bundles.ok) return <LoadFailed />;
  const locale = await getLocale();
  const format = await getFormatter();
  const manage = can(staff, P.tenantsManage);
  const v = res.data;
  const moduleName = (key: string) =>
    pickText(mods.data.find((m) => m.key === key)?.name, locale) || key;
  const since = (d: string) => format.dateTime(new Date(d), { dateStyle: "medium" });
  const bundleOptions = bundles.data
    .filter((b) => b.status === "active" && !v.bundles.some((x) => x.id === b.id))
    .map((b) => ({ value: b.id, label: pickText(b.name, locale) }));
  const moduleOptions = mods.data
    .filter((m) => !v.modules.some((x) => x.key === m.key))
    .map((m) => ({ value: m.key, label: moduleName(m.key) }));

  return (
    <div className="flex flex-col gap-6">
      <Link
        href="/organizations"
        className="text-primary text-sm underline-offset-4 hover:underline"
      >
        {t("back")}
      </Link>
      <PageHeader title={t("heading", { name: v.tenant.name })} intro={t("intro")} />

      <Card className="flex flex-col gap-3">
        <h2 className="text-lg font-semibold">{t("canUse")}</h2>
        {v.enabled.length === 0 ? (
          <p className="text-text-muted">{t("noneEnabled")}</p>
        ) : (
          <p>{v.enabled.map(moduleName).join(", ")}</p>
        )}
      </Card>

      <Card className="flex flex-col gap-4">
        <h2 className="text-lg font-semibold">{t("bundles")}</h2>
        {v.bundles.length === 0 ? (
          <p className="text-text-muted">{t("noBundles")}</p>
        ) : (
          <ul className="flex flex-col gap-3">
            {v.bundles.map((b) => {
              const name = pickText(b.name, locale);
              return (
                <li
                  key={b.id}
                  className="border-border flex flex-wrap items-start justify-between gap-3 border-b pb-3 last:border-0"
                >
                  <div>
                    <p className="font-medium">{name}</p>
                    <p className="text-text-muted text-sm">
                      {t(b.source === "default" ? "fromDefault" : "fromStaff", {
                        date: since(b.since),
                      })}
                    </p>
                  </div>
                  {manage ? (
                    <StatusAction
                      method="DELETE"
                      path={`/admin/tenants/${id}/bundles/${b.id}`}
                      label={t("remove")}
                      ariaLabel={t("removeLabel", { name })}
                      warning={t("removeBundleConfirm", { name, org: v.tenant.name })}
                      danger
                    />
                  ) : null}
                </li>
              );
            })}
          </ul>
        )}
        {manage && bundleOptions.length > 0 ? (
          <GrantForm
            id="bundle"
            label={t("addBundle")}
            button={t("give")}
            pathFor={`/admin/tenants/${id}/bundles/{value}`}
            options={bundleOptions}
          />
        ) : null}
      </Card>

      <Card className="flex flex-col gap-4">
        <h2 className="text-lg font-semibold">{t("single")}</h2>
        <p className="text-text-muted text-sm">{t("singleIntro")}</p>
        {v.modules.length === 0 ? (
          <p className="text-text-muted">{t("noSingle")}</p>
        ) : (
          <ul className="flex flex-col gap-3">
            {v.modules.map((m) => {
              const name = moduleName(m.key);
              return (
                <li
                  key={m.key}
                  className="border-border flex flex-wrap items-start justify-between gap-3 border-b pb-3 last:border-0"
                >
                  <div>
                    <p className="font-medium">{name}</p>
                    <p className="text-text-muted text-sm">
                      {t("fromStaff", { date: since(m.since) })}
                    </p>
                  </div>
                  {manage ? (
                    <StatusAction
                      method="DELETE"
                      path={`/admin/tenants/${id}/modules/${encodeURIComponent(m.key)}`}
                      label={t("remove")}
                      ariaLabel={t("removeLabel", { name })}
                      warning={t("removeModuleConfirm", { name, org: v.tenant.name })}
                      danger
                    />
                  ) : null}
                </li>
              );
            })}
          </ul>
        )}
        {manage && moduleOptions.length > 0 ? (
          <GrantForm
            id="module"
            label={t("addModule")}
            button={t("give")}
            pathFor={`/admin/tenants/${id}/modules/{value}`}
            options={moduleOptions}
          />
        ) : null}
      </Card>
    </div>
  );
}
