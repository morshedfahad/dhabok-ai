import type { Metadata } from "next";
import { getLocale, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Card } from "@dhabok/ui/card";
import { pickText } from "@dhabok/ui/localized";
import { loadForPage } from "@/lib/server-api";
import { getSite } from "@/lib/site";
import type { TenantModules } from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("orgs");
  return { title: t("tabModules") };
}

export default async function ModulesPage({ params }: { params: Promise<{ tenantId: string }> }) {
  const { tenantId } = await params;
  const t = await getTranslations("orgs");
  const locale = await getLocale();
  const fallback = (await getSite()).defaultLanguage;
  const text = (v: Record<string, string>) => pickText(v, locale, fallback);
  const res = await loadForPage<TenantModules>(
    `/tenants/${tenantId}/modules`,
    `/orgs/${tenantId}/modules`,
  );

  return (
    <div className="flex flex-col gap-4">
      <h1 className="text-xl font-semibold">{t("modulesTitle")}</h1>
      <p className="text-text-muted max-w-prose">{t("modulesIntro")}</p>
      {!res.ok ? (
        <Alert tone="danger">{t("modulesUnavailable")}</Alert>
      ) : (
        <>
          <p>
            {res.data.bundles.length === 0
              ? t("noPlan")
              : t("plan", { names: res.data.bundles.map((b) => text(b.name)).join(", ") })}
          </p>
          {res.data.modules.length === 0 ? (
            <p className="text-text-muted">{t("modulesComing")}</p>
          ) : (
            <ul className="grid gap-4 lg:grid-cols-2">
              {res.data.modules.map((m) => {
                const has = m.direct || m.bundles.length > 0;
                const state = m.enabled ? "included" : has ? "paused" : "notIncluded";
                return (
                  <li key={m.key}>
                    <Card className="flex h-full flex-col gap-2">
                      <div className="flex flex-wrap items-start justify-between gap-2">
                        <h2 className="text-lg font-semibold">{text(m.name)}</h2>
                        <span
                          className={
                            state === "included"
                              ? "rounded-ui bg-success-bg text-success px-2 py-0.5 text-sm"
                              : "rounded-ui bg-surface-muted px-2 py-0.5 text-sm"
                          }
                        >
                          {t(`moduleState.${state}`)}
                        </span>
                      </div>
                      <p className="text-text-muted text-sm">{text(m.description)}</p>
                      {m.enabled ? (
                        <p className="text-text-muted text-sm">
                          {m.bundles.length > 0
                            ? t("viaBundle", {
                                names: m.bundles.map((b) => text(b.name)).join(", "),
                              })
                            : t("viaDirect")}
                        </p>
                      ) : null}
                    </Card>
                  </li>
                );
              })}
            </ul>
          )}
        </>
      )}
    </div>
  );
}
