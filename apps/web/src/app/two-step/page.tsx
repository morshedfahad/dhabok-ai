import type { Metadata } from "next";
import { redirect } from "next/navigation";
import { getTranslations } from "next-intl/server";

import { SignOutButton } from "@/components/auth/token-forms";
import { VerifyForm } from "@/components/auth/two-step";
import { AuthPanel, Card, PageHeader } from "@dhabok/ui/card";
import { safeNext, signInUrl } from "@/lib/safe-next";
import { apiGet } from "@/lib/server-api";
import type { MfaStatusView } from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("twoStep");
  return { title: t("title") };
}

/** After signing in, accounts with two-step verification enter a code here. */
export default async function TwoStepPage({
  searchParams,
}: {
  searchParams: Promise<Record<string, string | string[] | undefined>>;
}) {
  const next = safeNext((await searchParams).next);
  const status = await apiGet<MfaStatusView>("/auth/mfa");
  if (!status.ok && status.error.status === 401) redirect(signInUrl(next));
  if (status.ok && (!status.data.enrolled || status.data.session_verified)) redirect(next);
  const t = await getTranslations();

  return (
    <AuthPanel>
      <PageHeader title={t("twoStep.title")} />
      <Card>
        {status.ok ? <VerifyForm next={next} /> : <p role="alert">{t("errors.generic")}</p>}
      </Card>
      <div className="flex justify-center">
        <SignOutButton />
      </div>
    </AuthPanel>
  );
}
