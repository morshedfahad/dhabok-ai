import type { Metadata } from "next";
import { getFormatter, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Card } from "@dhabok/ui/card";
import { GoogleActions } from "@/components/connections/google-actions";
import { apiGet } from "@/lib/server-api";
import type { ConnectionsPage } from "@/lib/types";

export const dynamic = "force-dynamic";

const OUTCOMES = ["connected", "denied", "failed"] as const;
type Outcome = (typeof OUTCOMES)[number];

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("connections");
  return { title: t("title") };
}

export default async function ConnectionsPageView({
  params,
  searchParams,
}: {
  params: Promise<{ tenantId: string }>;
  searchParams: Promise<{ google?: string | string[] }>;
}) {
  const { tenantId } = await params;
  const { google: rawOutcome } = await searchParams;
  const outcome = OUTCOMES.find((o) => o === rawOutcome) as Outcome | undefined;
  const t = await getTranslations("connections");
  const format = await getFormatter();
  const res = await apiGet<ConnectionsPage>(`/tenants/${tenantId}/connections`);

  return (
    <div className="flex flex-col gap-4">
      <h1 className="text-xl font-semibold">{t("title")}</h1>
      <p className="text-text-muted max-w-prose">{t("intro")}</p>
      {outcome ? (
        <Alert tone={outcome === "connected" ? "success" : "danger"}>
          {t(`outcome.${outcome}`)}
        </Alert>
      ) : null}
      {!res.ok ? (
        <Alert tone={res.error.status === 403 ? "info" : "danger"}>
          {res.error.status === 403 ? t("moduleOff") : t("unavailable")}
        </Alert>
      ) : (
        <Card className="flex max-w-3xl flex-col gap-3">
          <h2 className="text-lg font-semibold">{t("google")}</h2>
          <p className="text-text-muted text-sm">{t("googleIntro")}</p>
          {res.data.google ? (
            <>
              <p className="break-words">
                {t("connectedAs", {
                  email: res.data.google.google_email,
                  date: format.dateTime(new Date(res.data.google.created_at), {
                    dateStyle: "medium",
                  }),
                })}
                {res.data.google.connected_by_name
                  ? ` ${t("connectedBy", { name: res.data.google.connected_by_name })}`
                  : ""}
              </p>
              {res.data.google.status === "needs_reconnect" ? (
                <Alert tone="danger">{t("needsReconnect")}</Alert>
              ) : null}
            </>
          ) : (
            <p className="text-text-muted">{t("notConnected")}</p>
          )}
          {!res.data.google_available ? (
            <p className="text-text-muted text-sm">{t("notAvailable")}</p>
          ) : res.data.can_manage ? (
            <GoogleActions tenantId={tenantId} connected={Boolean(res.data.google)} />
          ) : (
            <p className="text-text-muted text-sm">{t("ownersOnly")}</p>
          )}
        </Card>
      )}
    </div>
  );
}
