import type { Metadata } from "next";
import Link from "next/link";
import { getTranslations } from "next-intl/server";

import { ForgotPasswordForm } from "@/components/auth/token-forms";
import { AuthPanel, Card, PageHeader } from "@/components/ui/card";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("auth");
  return { title: t("forgotTitle") };
}

export default async function ForgotPasswordPage() {
  const t = await getTranslations("auth");
  return (
    <AuthPanel>
      <PageHeader title={t("forgotTitle")} intro={t("forgotIntro")} />
      <Card>
        <ForgotPasswordForm />
      </Card>
      <p className="text-center text-sm">
        <Link
          href="/sign-in"
          className="text-primary font-medium underline-offset-4 hover:underline"
        >
          {t("backToSignIn")}
        </Link>
      </p>
    </AuthPanel>
  );
}
