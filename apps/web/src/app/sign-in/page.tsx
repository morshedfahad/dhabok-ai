import type { Metadata } from "next";
import Link from "next/link";
import { redirect } from "next/navigation";
import { getTranslations } from "next-intl/server";

import { EmailCodeForm } from "@/components/auth/email-code-form";
import { GoogleOutcomeAlert, GoogleSignIn } from "@/components/auth/google-sign-in";
import { SignInForm } from "@/components/auth/sign-in-form";
import { AuthPanel, Card, PageHeader } from "@dhabok/ui/card";
import { safeNext } from "@/lib/safe-next";
import { googleOutcome } from "@/lib/google-sign-in";
import { getSession } from "@/lib/server-api";
import { getSite } from "@/lib/site";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("auth");
  return { title: t("signInTitle") };
}

export default async function SignInPage({
  searchParams,
}: {
  searchParams: Promise<Record<string, string | string[] | undefined>>;
}) {
  const params = await searchParams;
  const next = safeNext(params.next);
  if (await getSession()) redirect(next);
  const t = await getTranslations("auth");
  const site = await getSite();
  return (
    <AuthPanel>
      <PageHeader title={t("signInTitle")} intro={t("signInIntro")} />
      <Card>
        <div className="flex flex-col gap-4">
          <GoogleOutcomeAlert outcome={googleOutcome(params.google)} />
          {site.googleSignIn ? <GoogleSignIn next={next} /> : null}
          <SignInForm next={next} />
          {site.emailCode ? <EmailCodeForm next={next} /> : null}
        </div>
      </Card>
      <p className="text-text-muted text-center text-sm">
        {t("noAccount")}{" "}
        <Link
          href={`/sign-up?next=${encodeURIComponent(next)}`}
          className="text-primary font-medium underline-offset-4 hover:underline"
        >
          {t("createAccount")}
        </Link>
      </p>
    </AuthPanel>
  );
}
