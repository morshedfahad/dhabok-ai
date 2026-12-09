import type { Metadata } from "next";
import { getTranslations } from "next-intl/server";

import { SignOutButton } from "@/components/auth/token-forms";
import { EnrollFlow, TurnOffForm } from "@/components/auth/two-step";
import { Card, PageHeader } from "@dhabok/ui/card";
import { apiGet, requireSession } from "@/lib/server-api";
import type { MfaStatusView } from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("account");
  return { title: t("title") };
}

export default async function AccountPage() {
  const { user } = await requireSession("/account");
  const t = await getTranslations("account");
  const tp = await getTranslations("preferences");
  const ts = await getTranslations("twoStep");
  const mfa = await apiGet<MfaStatusView>("/auth/mfa");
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
        <h2 className="text-lg font-semibold">{ts("sectionTitle")}</h2>
        <div className="mt-3 flex flex-col gap-4">
          {!mfa.ok ? (
            <p role="alert">{ts("loadFailed")}</p>
          ) : mfa.data.enrolled ? (
            <>
              <p>
                <span className="font-medium">{ts("on")}</span>{" "}
                <span className="text-text-muted">
                  {ts("recoveryLeft", { count: mfa.data.recovery_codes_left })}
                </span>
              </p>
              <TurnOffForm />
            </>
          ) : (
            <EnrollFlow />
          )}
        </div>
      </Card>
      <Card>
        <h2 className="text-lg font-semibold">{t("signOutTitle")}</h2>
        <p className="text-text-muted mt-1 mb-4">{t("signOutBody")}</p>
        <SignOutButton />
      </Card>
    </div>
  );
}
