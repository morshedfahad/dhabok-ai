import { Building2, ChevronRight } from "lucide-react";
import type { Metadata } from "next";
import Link from "next/link";
import { getTranslations } from "next-intl/server";

import { CreateOrgForm } from "@/components/orgs/forms";
import { Alert } from "@/components/ui/alert";
import { Card, PageHeader } from "@/components/ui/card";
import { loose } from "@/lib/i18n-dynamic";
import { roleLabel } from "@/lib/roles";
import { loadForPage, requireSession } from "@/lib/server-api";
import type { TenantView } from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("orgs");
  return { title: t("title") };
}

export default async function OrgsPage() {
  await requireSession("/orgs");
  const t = await getTranslations("orgs");
  const tr = loose(await getTranslations("roles"));
  const te = await getTranslations("errors");
  const res = await loadForPage<TenantView[]>("/tenants", "/orgs");
  const label = (role: string) => roleLabel(tr, role);

  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={t("title")} intro={t("intro")} />

      {!res.ok ? (
        <Alert tone="danger">{te("generic")}</Alert>
      ) : res.data.length === 0 ? (
        <Alert tone="info">{t("empty")}</Alert>
      ) : (
        <ul className="grid gap-3 md:grid-cols-2">
          {res.data.map((org) => (
            <li key={org.id}>
              <Link
                href={`/orgs/${org.id}`}
                className="rounded-ui border-border bg-surface hover:bg-surface-muted flex items-center gap-4 border p-4"
              >
                <Building2 aria-hidden="true" className="text-primary size-6 shrink-0" />
                <span className="flex min-w-0 flex-1 flex-col">
                  <span className="truncate font-semibold">{org.name}</span>
                  <span className="text-text-muted truncate text-sm">
                    {org.my_roles.map(label).join(", ")}
                  </span>
                </span>
                <ChevronRight aria-hidden="true" className="text-text-muted size-5 shrink-0" />
              </Link>
            </li>
          ))}
        </ul>
      )}

      <Card>
        <h2 className="mb-4 text-lg font-semibold">{t("newOrg")}</h2>
        <CreateOrgForm />
      </Card>
    </div>
  );
}
