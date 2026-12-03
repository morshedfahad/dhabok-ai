import { AuthPanel, Card, PageHeader } from "@dhabok/ui/card";
import { safeNext } from "@dhabok/ui/safe-next";
import type { Metadata } from "next";
import { redirect } from "next/navigation";
import { getTranslations } from "next-intl/server";

import { SignInForm } from "@/components/auth/sign-in-form";
import { getStaffState } from "@/lib/server-api";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("auth");
  return { title: t("signInTitle") };
}

export default async function SignInPage({
  searchParams,
}: {
  searchParams: Promise<{ next?: string | string[] }>;
}) {
  const next = safeNext((await searchParams).next, "/");
  // Already in: go straight on. Half-way (signed in, two-step pending, or no
  // staff role): the page they asked for sends them to the right step.
  if ((await getStaffState()).kind !== "signed-out") redirect(next);
  const t = await getTranslations("auth");
  return (
    <AuthPanel>
      <PageHeader title={t("signInTitle")} intro={t("signInIntro")} />
      <Card>
        <SignInForm next={next} />
      </Card>
    </AuthPanel>
  );
}
