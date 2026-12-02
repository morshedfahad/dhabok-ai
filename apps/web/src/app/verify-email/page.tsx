import type { Metadata } from "next";
import { getTranslations } from "next-intl/server";

import { VerifyEmailForm } from "@/components/auth/token-forms";
import { Alert } from "@/components/ui/alert";
import { AuthPanel, Card, PageHeader } from "@/components/ui/card";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("auth");
  return { title: t("verifyTitle") };
}

export default async function VerifyEmailPage({
  searchParams,
}: {
  searchParams: Promise<Record<string, string | string[] | undefined>>;
}) {
  const { token } = await searchParams;
  const t = await getTranslations("auth");
  return (
    <AuthPanel>
      <PageHeader title={t("verifyTitle")} intro={t("verifyIntro")} />
      <Card>
        {typeof token === "string" && token ? (
          <VerifyEmailForm token={token} />
        ) : (
          <Alert tone="danger">{t("missingToken")}</Alert>
        )}
      </Card>
    </AuthPanel>
  );
}
