import { AuthPanel, Card, PageHeader } from "@dhabok/ui/card";
import { safeNext } from "@dhabok/ui/safe-next";
import type { Metadata } from "next";
import { redirect } from "next/navigation";
import { getTranslations } from "next-intl/server";

import { EnrollFlow, VerifyForm } from "@/components/auth/two-step";
import { apiGet, withNext } from "@/lib/server-api";
import type { MfaStatusView } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("twoStep");
  return { title: t("title") };
}

export default async function TwoStepPage({
  searchParams,
}: {
  searchParams: Promise<{ next?: string | string[] }>;
}) {
  const next = safeNext((await searchParams).next, "/");
  const status = await apiGet<MfaStatusView>("/auth/mfa");
  if (!status.ok && status.error.status === 401) redirect(withNext("/sign-in", next));
  if (status.ok && status.data.session_verified) redirect(next);
  const t = await getTranslations();

  return (
    <AuthPanel>
      <PageHeader title={t("twoStep.title")} />
      <Card>
        {!status.ok ? (
          <p role="alert">{t("common.loadFailed")}</p>
        ) : status.data.enrolled ? (
          <VerifyForm next={next} />
        ) : (
          <EnrollFlow next={next} />
        )}
      </Card>
    </AuthPanel>
  );
}
