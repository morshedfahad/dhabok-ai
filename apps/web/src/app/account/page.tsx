import type { Metadata } from "next";
import { getTranslations } from "next-intl/server";

import { SignOutButton } from "@/components/auth/token-forms";
import { Card, PageHeader } from "@/components/ui/card";
import { requireSession } from "@/lib/server-api";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("account");
  return { title: t("title") };
}

export default async function AccountPage() {
  const { user } = await requireSession("/account");
  const t = await getTranslations("account");
  const tp = await getTranslations("preferences");
  const rows = [
    { label: t("name"), value: user.display_name },
    { label: t("email"), value: user.email },
    { label: t("emailStatus"), value: user.email_verified ? t("verified") : t("notVerified") },
    { label: t("language"), value: user.locale === "bn-BD" ? tp("languageBn") : tp("languageEn") },
  ];

  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={t("title")} intro={t("intro")} />
      <Card>
        <dl className="grid gap-4 sm:grid-cols-[12rem_1fr]">
          {rows.map((row) => (
            <div key={row.label} className="contents">
              <dt className="text-text-muted text-sm font-medium">{row.label}</dt>
              <dd className="break-all">{row.value}</dd>
            </div>
          ))}
        </dl>
      </Card>
      <Card>
        <h2 className="text-lg font-semibold">{t("signOutTitle")}</h2>
        <p className="text-text-muted mt-1 mb-4">{t("signOutBody")}</p>
        <SignOutButton />
      </Card>
    </div>
  );
}
