import { Card, PageHeader } from "@dhabok/ui/card";
import type { Metadata } from "next";
import Link from "next/link";
import { getTranslations } from "next-intl/server";

import { LoadFailed, NoPermission } from "@/components/list-tools";
import { BundleForm } from "@/components/modules/bundle-form";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { AdminModuleView, LanguageView } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("bundles");
  return { title: t("newTitle") };
}

export default async function NewBundlePage() {
  const staff = await requireStaff("/bundles/new");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("bundles");
  if (!can(staff, P.modulesManage) || !can(staff, P.settingsRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("newTitle")} />
        <NoPermission />
      </div>
    );
  }
  const [mods, langs] = await Promise.all([
    apiGet<AdminModuleView[]>("/admin/modules"),
    apiGet<LanguageView[]>("/admin/languages"),
  ]);
  if (!mods.ok || !langs.ok) return <LoadFailed />;
  return (
    <div className="flex flex-col gap-6">
      <Link href="/bundles" className="text-primary text-sm underline-offset-4 hover:underline">
        {t("back")}
      </Link>
      <PageHeader title={t("newTitle")} intro={t("newIntro")} />
      <Card>
        <BundleForm modules={mods.data} languages={langs.data} />
      </Card>
    </div>
  );
}
