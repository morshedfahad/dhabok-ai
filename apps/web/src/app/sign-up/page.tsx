import type { Metadata } from "next";
import Link from "next/link";
import { redirect } from "next/navigation";
import { getTranslations } from "next-intl/server";

import { GoogleSignIn } from "@/components/auth/google-sign-in";
import { SignUpForm } from "@/components/auth/sign-up-form";
import { AuthPanel, Card, PageHeader } from "@dhabok/ui/card";
import { safeNext } from "@/lib/safe-next";
import { getSession } from "@/lib/server-api";
import { getSite } from "@/lib/site";
import { invitationToken } from "@/lib/site-config";
import { Alert } from "@dhabok/ui/alert";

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
  const token = invitationToken(next);
  const site = await getSite();
  const closed = site.signUp === "invite_only" && token === null;
  return (
    <AuthPanel>
      <PageHeader title={t("signUpTitle")} intro={closed ? undefined : t("signUpIntro")} />
      <Card>
        {closed ? (
          <Alert tone="info">{t("inviteOnly")}</Alert>
        ) : (
          <div className="flex flex-col gap-4">
            {site.googleSignIn ? <GoogleSignIn next={next} /> : null}
            <SignUpForm invitationToken={token} />
          </div>
        )}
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
