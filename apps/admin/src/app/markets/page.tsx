import { Card, PageHeader } from "@dhabok/ui/card";
import { pickText } from "@dhabok/ui/localized";
import type { Metadata } from "next";
import { getLocale, getTranslations } from "next-intl/server";

import { LoadFailed, NoPermission } from "@/components/list-tools";
import { MarketSourceForm } from "@/components/markets/market-source-form";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { MarketSourceView } from "@/lib/types";

export const dynamic = "force-dynamic";

function Badge({ tone, children }: { tone: "ok" | "off" | "plain"; children: React.ReactNode }) {
  const cls =
    tone === "ok"
      ? "bg-success-bg text-success"
      : tone === "off"
        ? "bg-danger-bg text-danger"
        : "bg-surface-muted";
  return <span className={`rounded-ui px-2 py-0.5 text-sm ${cls}`}>{children}</span>;
}

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("markets");
  return { title: t("title") };
}

export default async function MarketsPage() {
  const staff = await requireStaff("/markets");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("markets");
  if (!can(staff, P.modulesRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }
  const sources = await apiGet<MarketSourceView[]>("/admin/markets");
  if (!sources.ok) return <LoadFailed />;
  const locale = await getLocale();
  const canManage = can(staff, P.modulesManage);

  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={t("title")} intro={t("intro")} />
      <ul className="flex flex-col gap-4">
        {sources.data.map((s) => (
          <li key={s.market}>
            <Card className="flex flex-col gap-4">
              <div className="flex flex-wrap items-baseline justify-between gap-2">
                <h2 className="font-semibold">{pickText(s.name, locale, "en")}</h2>
                <span className="flex flex-wrap gap-2">
                  <Badge tone="plain">{t(s.kind === "finnhub" ? "kindFinnhub" : "kindDse")}</Badge>
                  <Badge tone={s.enabled ? "ok" : "off"}>{s.enabled ? t("on") : t("off")}</Badge>
                </span>
              </div>
              <p className="text-text-muted text-sm">
                {t(s.kind === "finnhub" ? "aboutFinnhub" : "aboutDse")}
              </p>
              <MarketSourceForm source={s} canManage={canManage} />
            </Card>
          </li>
        ))}
      </ul>
    </div>
  );
}
