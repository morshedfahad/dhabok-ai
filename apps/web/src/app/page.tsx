import { ArrowRight } from "lucide-react";
import Link from "next/link";
import { getTranslations } from "next-intl/server";

import { buttonVariants } from "@/components/ui/button";

export default async function HomePage() {
  const t = await getTranslations("home");
  return (
    <div className="flex flex-col gap-6">
      <header className="flex flex-col gap-2">
        <h1 className="text-2xl font-semibold tracking-tight md:text-3xl">{t("title")}</h1>
        <p className="text-text-muted max-w-prose">{t("intro")}</p>
      </header>

      <section
        aria-labelledby="phase-title"
        className="rounded-ui border-border bg-surface border p-5 md:p-6"
      >
        <h2 id="phase-title" className="text-lg font-semibold">
          {t("phaseTitle")}
        </h2>
        <p className="text-text-muted mt-2 max-w-prose">{t("phaseBody")}</p>
        <Link href="/status" className={buttonVariants({ className: "mt-4" })}>
          {t("statusLink")}
          <ArrowRight aria-hidden="true" className="size-4" />
        </Link>
      </section>
    </div>
  );
}
