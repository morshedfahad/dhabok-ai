import type { Metadata } from "next";
import Link from "next/link";
import { redirect } from "next/navigation";
import { getTranslations } from "next-intl/server";

import { SignUpForm } from "@/components/auth/sign-up-form";
import { AuthPanel, Card, PageHeader } from "@/components/ui/card";
import { safeNext } from "@/lib/safe-next";
import { getSession } from "@/lib/server-api";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("auth");
  return { title: t("signUpTitle") };
}

export default async function SignUpPage({
  searchParams,
}: {
  searchParams: Promise<Record<string, string | string[] | undefined>>;
}) {
  const next = safeNext((await searchParams).next);
  if (await getSession()) redirect(next);
  const t = await getTranslations("auth");
  return (
    <AuthPanel>
      <PageHeader title={t("signUpTitle")} intro={t("signUpIntro")} />
      <Card>
        <SignUpForm />
      </Card>
      <p className="text-text-muted text-center text-sm">
        {t("haveAccount")}{" "}
        <Link
          href={`/sign-in?next=${encodeURIComponent(next)}`}
          className="text-primary font-medium underline-offset-4 hover:underline"
        >
          {t("signIn")}
        </Link>
      </p>
    </AuthPanel>
  );
}
