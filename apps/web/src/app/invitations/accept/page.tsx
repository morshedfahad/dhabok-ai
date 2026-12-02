import type { Metadata } from "next";
import Link from "next/link";
import { getTranslations } from "next-intl/server";

import { AcceptInvitationButton } from "@/components/auth/token-forms";
import { Alert } from "@/components/ui/alert";
import { buttonVariants } from "@/components/ui/button";
import { AuthPanel, Card, PageHeader } from "@/components/ui/card";
import { getSession } from "@/lib/server-api";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("auth");
  return { title: t("invitationTitle") };
}

export default async function AcceptInvitationPage({
  searchParams,
}: {
  searchParams: Promise<Record<string, string | string[] | undefined>>;
}) {
  const { token } = await searchParams;
  const t = await getTranslations("auth");
  const valid = typeof token === "string" && token.length > 0;
  const session = valid ? await getSession() : null;
  const back = valid ? `/invitations/accept?token=${encodeURIComponent(token)}` : "/";

  return (
    <AuthPanel>
      <PageHeader title={t("invitationTitle")} intro={t("invitationIntro")} />
      <Card>
        {!valid ? (
          <Alert tone="danger">{t("missingToken")}</Alert>
        ) : session ? (
          <div className="flex flex-col gap-4">
            <p>{t("acceptAs", { email: session.user.email })}</p>
            <AcceptInvitationButton token={token} />
          </div>
        ) : (
          <div className="flex flex-col gap-4">
            <p>{t("invitationSignIn")}</p>
            <div className="flex flex-col gap-3 sm:flex-row">
              <Link href={`/sign-in?next=${encodeURIComponent(back)}`} className={buttonVariants()}>
                {t("signIn")}
              </Link>
              <Link
                href={`/sign-up?next=${encodeURIComponent(back)}`}
                className={buttonVariants({ variant: "outline" })}
              >
                {t("createAccount")}
              </Link>
            </div>
          </div>
        )}
      </Card>
    </AuthPanel>
  );
}
