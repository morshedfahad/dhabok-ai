import type { Metadata } from "next";
import { getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Kotha } from "@/components/kotha/kotha";
import type { KothaStatus } from "@/lib/kotha";
import { getSession, loadForPage } from "@/lib/server-api";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("kotha");
  return { title: t("name") };
}

export default async function KothaPage({ params }: { params: Promise<{ tenantId: string }> }) {
  const { tenantId } = await params;
  const t = await getTranslations("kotha");
  const [status, session] = await Promise.all([
    loadForPage<KothaStatus>(`/tenants/${tenantId}/kotha-ko`, `/orgs/${tenantId}/kotha-ko`),
    getSession(),
  ]);
  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-2">
        <h1 className="text-xl font-semibold">
          {t("name")} <span className="text-text-muted font-normal">· কথা কও</span>
        </h1>
        <p className="text-text-muted max-w-prose">{t("intro")}</p>
      </div>
      {!status.ok ? (
        <Alert tone="danger">{t("problem.failed")}</Alert>
      ) : status.data.models.chat.length === 0 ? (
        <Alert tone="info">{t("problem.notSetUp")}</Alert>
      ) : (
        <Kotha
          tenantId={tenantId}
          status={status.data}
          userName={session?.user.display_name ?? ""}
        />
      )}
    </div>
  );
}
