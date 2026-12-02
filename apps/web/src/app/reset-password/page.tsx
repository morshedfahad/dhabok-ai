import type { Metadata } from "next";
import Link from "next/link";
import { getTranslations } from "next-intl/server";

import { ResetPasswordForm } from "@/components/auth/token-forms";
import { Alert } from "@/components/ui/alert";
import { AuthPanel, Card, PageHeader } from "@/components/ui/card";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("auth");
  return { title: t("resetTitle") };
}

export default async function ResetPasswordPage({
  searchParams,
}: {
  searchParams: Promise<Record<string, string | string[] | undefined>>;
}) {
  const { token } = await searchParams;
  const t = await getTranslations("auth");
  return (
    <AuthPanel>
      <PageHeader title={t("resetTitle")} intro={t("resetIntro")} />
      <Card>
        {typeof token === "string" && token ? (
          <ResetPasswordForm token={token} />
        ) : (
          <Alert tone="danger">
            <p>{t("missingToken")}</p>
            <Link href="/forgot-password" className="mt-2 inline-block font-medium underline">
              {t("forgotLink")}
            </Link>
          </Alert>
        )}
      </Card>
    </AuthPanel>
  );
}
