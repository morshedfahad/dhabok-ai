import { AuthPanel, Card, PageHeader } from "@dhabok/ui/card";
import type { Metadata } from "next";
import { redirect } from "next/navigation";
import { getTranslations } from "next-intl/server";

import { SignOutButton } from "@/components/auth/sign-out-button";
import { apiGet, getStaffState } from "@/lib/server-api";
import type { SessionView } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("noAccess");
  return { title: t("title") };
}

/** Signed in, but the account has no staff role. */
export default async function NoAccessPage() {
  const state = await getStaffState();
  if (state.kind === "signed-out") redirect("/sign-in");
  if (state.kind !== "not-staff") redirect("/");
  const session = await apiGet<SessionView>("/auth/session");
  const t = await getTranslations("noAccess");
  return (
    <AuthPanel>
      <PageHeader title={t("title")} />
      <Card className="flex flex-col items-start gap-4">
        <p>{t("body", { email: session.ok ? session.data.user.email : "" })}</p>
        <SignOutButton variant="primary" />
      </Card>
    </AuthPanel>
  );
}
