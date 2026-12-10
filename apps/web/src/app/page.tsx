import { ArrowRight } from "lucide-react";
import Link from "next/link";
import { redirect } from "next/navigation";
import { getTranslations } from "next-intl/server";

import { buttonVariants } from "@dhabok/ui/button";
import { Landing } from "@/components/landing/landing";
import { apiGet, getSession } from "@/lib/server-api";
import type { TenantView } from "@/lib/types";

export const dynamic = "force-dynamic";

export default async function HomePage() {
  const t = await getTranslations("home");
  const session = await getSession();
  if (session) {
    // With one organization, its home is the starting point.
    const orgs = await apiGet<TenantView[]>("/tenants");
    if (orgs.ok && orgs.data.length === 1 && orgs.data[0]) redirect(`/orgs/${orgs.data[0].id}`);
  } else {
    return <Landing />;
  }
  return (
    <div className="flex flex-col gap-6">
      <header className="flex flex-col gap-2">
        <h1 className="text-2xl font-semibold tracking-tight md:text-3xl">
          {session ? t("welcomeBack", { name: session.user.display_name }) : t("title")}
        </h1>
        <p className="text-text-muted max-w-prose">{t("intro")}</p>
      </header>

      <section
        aria-labelledby="start-title"
        className="rounded-ui border-border bg-surface border p-5 md:p-6"
      >
        <h2 id="start-title" className="text-lg font-semibold">
          {session ? t("nextTitle") : t("startTitle")}
        </h2>
        <p className="text-text-muted mt-2 max-w-prose">
          {session ? t("nextBody") : t("startBody")}
        </p>
        <div className="mt-4 flex flex-col gap-3 sm:flex-row">
          {session ? (
            <Link href="/orgs" className={buttonVariants()}>
              {t("openOrgs")}
              <ArrowRight aria-hidden="true" className="size-4" />
            </Link>
          ) : (
            <>
              <Link href="/sign-up" className={buttonVariants()}>
                {t("signUp")}
                <ArrowRight aria-hidden="true" className="size-4" />
              </Link>
              <Link href="/sign-in" className={buttonVariants({ variant: "outline" })}>
                {t("signIn")}
              </Link>
            </>
          )}
          <Link href="/status" className={buttonVariants({ variant: "ghost" })}>
            {t("statusLink")}
          </Link>
        </div>
      </section>
    </div>
  );
}
