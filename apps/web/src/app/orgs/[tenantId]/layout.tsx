import type { ReactNode } from "react";
import { getTranslations } from "next-intl/server";
import { Mic } from "lucide-react";
import Link from "next/link";

import { OrgTabs } from "@/components/orgs/org-tabs";
import { OrgPublisher } from "@/components/shell/org-store";
import { loose } from "@dhabok/ui/i18n-dynamic";
import { roleLabel } from "@/lib/roles";
import { fallbackEntries } from "@/lib/org-tabs";
import { apiGet, loadForPage } from "@/lib/server-api";
import type { NavEntry, TenantView } from "@/lib/types";

export default async function OrgLayout({
  params,
  children,
}: {
  params: Promise<{ tenantId: string }>;
  children: ReactNode;
}) {
  const { tenantId } = await params;
  const t = await getTranslations("orgs");
  const tr = loose(await getTranslations("roles"));
  const [res, nav] = await Promise.all([
    loadForPage<TenantView>(`/tenants/${tenantId}`, `/orgs/${tenantId}`),
    apiGet<NavEntry[]>(`/tenants/${tenantId}/navigation`),
  ]);
  const org = res.ok ? res.data : null;
  const entries = nav.ok ? nav.data.map((e) => e.key) : fallbackEntries;

  return (
    <div className="flex flex-col gap-6">
      {org ? <OrgPublisher org={{ id: org.id, name: org.name, entries }} /> : null}
      <div className="flex flex-col gap-2">
        <Link href="/orgs" className="text-primary text-sm underline-offset-4 hover:underline">
          {t("allOrgs")}
        </Link>
        <div className="flex flex-wrap items-center justify-between gap-3">
          <p className="text-2xl font-semibold tracking-tight break-words md:text-3xl">
            {org?.name ?? t("title")}
          </p>
          <Link
            href={`/orgs/${tenantId}/kotha-ko`}
            className="bg-primary text-primary-fg hidden min-h-11 items-center gap-2 rounded-full px-4 text-sm font-medium shadow-[0_0_16px_var(--color-primary)] transition-transform hover:scale-[1.03] active:scale-95 md:inline-flex"
          >
            <Mic aria-hidden="true" className="size-4" />
            {t("kotha")}
          </Link>
        </div>
        {org ? (
          <p className="text-text-muted text-sm">
            {t("yourRoles")}: {org.my_roles.map((r) => roleLabel(tr, r)).join(", ")}
          </p>
        ) : null}
      </div>
      <OrgTabs tenantId={tenantId} entries={entries} />
      {children}
    </div>
  );
}
