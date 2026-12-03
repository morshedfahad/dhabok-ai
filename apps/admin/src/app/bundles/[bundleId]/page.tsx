import { Card, PageHeader } from "@dhabok/ui/card";
import { pickText } from "@dhabok/ui/localized";
import type { Metadata } from "next";
import Link from "next/link";
import { getLocale, getTranslations } from "next-intl/server";

import { LoadFailed, NoPermission } from "@/components/list-tools";
import { BundleForm } from "@/components/modules/bundle-form";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { AdminModuleView, BundleView, LanguageView } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("bundles");
  return { title: t("editTitle") };
}

export default async function BundlePage({ params }: { params: Promise<{ bundleId: string }> }) {
  const { bundleId } = await params;
  const staff = await requireStaff(`/bundles/${bundleId}`);
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("bundles");
  if (!can(staff, P.modulesRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("editTitle")} />
        <NoPermission />
      </div>
    );
  }
  const canEdit = can(staff, P.modulesManage) && can(staff, P.settingsRead);
  const [bundle, mods, langs] = await Promise.all([
    apiGet<BundleView>(`/admin/bundles/${encodeURIComponent(bundleId)}`),
    apiGet<AdminModuleView[]>("/admin/modules"),
    canEdit ? apiGet<LanguageView[]>("/admin/languages") : Promise.resolve(null),
  ]);
  if (!bundle.ok || !mods.ok) return <LoadFailed />;
  const locale = await getLocale();
  const b = bundle.data;

  return (
    <div className="flex flex-col gap-6">
      <Link href="/bundles" className="text-primary text-sm underline-offset-4 hover:underline">
        {t("back")}
      </Link>
      <PageHeader
        title={pickText(b.name, locale)}
        intro={t("editIntro", { count: b.tenant_count })}
      />
      <Card>
        {canEdit && langs?.ok ? (
          <BundleForm bundle={b} modules={mods.data} languages={langs.data} />
        ) : (
          <ul className="list-inside list-disc">
            {b.modules.map((k) => (
              <li key={k}>{pickText(mods.data.find((m) => m.key === k)?.name, locale) || k}</li>
            ))}
          </ul>
        )}
      </Card>
    </div>
  );
}
