import { Card, PageHeader } from "@dhabok/ui/card";
import type { Metadata } from "next";
import { getTranslations } from "next-intl/server";

import { LoadFailed, NoPermission } from "@/components/list-tools";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { RoleView } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("roles");
  return { title: t("title") };
}

const kinds = ["platform", "tenant", "bundle"] as const;

export default async function RolesPage() {
  const staff = await requireStaff("/roles");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("roles");
  if (!can(staff, P.rolesRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }
  const res = await apiGet<RoleView[]>("/admin/roles");
  if (!res.ok) return <LoadFailed />;
  const scope = (s: string) =>
    t.has(`scopes.${s}` as "scopes.tenant") ? t(`scopes.${s}` as "scopes.tenant") : s;

  return (
    <div className="flex flex-col gap-8">
      <PageHeader title={t("title")} intro={t("intro")} />
      {kinds.map((kind) => {
        const roles = res.data.filter((r) => r.kind === kind);
        if (roles.length === 0) return null;
        return (
          <section key={kind} aria-labelledby={`roles-${kind}`} className="flex flex-col gap-3">
            <h2 id={`roles-${kind}`} className="text-lg font-semibold">
              {t(kind)}
            </h2>
            <ul className="grid gap-3 lg:grid-cols-2">
              {roles.map((r) => (
                <li key={r.key}>
                  <Card className="flex h-full flex-col gap-2 p-4 md:p-4">
                    <h3 className="font-mono font-semibold break-all" translate="no">
                      {r.key}
                    </h3>
                    <p className="text-text-muted text-sm">
                      {t("appliesTo")}: {scope(r.scope_level)}
                    </p>
                    {r.permissions.length === 0 ? (
                      <p className="text-text-muted text-sm">{t("noPermissions")}</p>
                    ) : (
                      <ul aria-label={t("permissions")} className="flex flex-wrap gap-1.5">
                        {r.permissions.map((p) => (
                          <li
                            key={p}
                            translate="no"
                            className="rounded-ui bg-surface-muted px-2 py-0.5 font-mono text-xs"
                          >
                            {p}
                          </li>
                        ))}
                      </ul>
                    )}
                  </Card>
                </li>
              ))}
            </ul>
          </section>
        );
      })}
    </div>
  );
}
