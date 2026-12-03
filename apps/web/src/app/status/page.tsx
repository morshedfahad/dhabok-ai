import { CircleAlert, CircleCheck, CircleX } from "lucide-react";
import type { Metadata } from "next";
import { getFormatter, getTranslations } from "next-intl/server";

import { getReadiness, type CheckStatus } from "@/lib/api";
import { cn } from "@dhabok/ui/cn";

// Always live: never cache readiness.
export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("status");
  return { title: t("title") };
}

const knownServices = ["postgres", "redis", "object_storage", "smtp"] as const;
type KnownService = (typeof knownServices)[number];
const isKnown = (name: string): name is KnownService =>
  (knownServices as readonly string[]).includes(name);

function StatusBadge({ status, label }: { status: CheckStatus; label: string }) {
  const Icon = status === "up" ? CircleCheck : CircleX;
  return (
    <span
      className={cn(
        "inline-flex items-center gap-1.5 rounded-full px-2.5 py-1 text-sm font-medium",
        status === "up" ? "bg-success-bg text-success" : "bg-danger-bg text-danger",
      )}
    >
      <Icon aria-hidden="true" className="size-4" />
      {label}
    </span>
  );
}

export default async function StatusPage() {
  const t = await getTranslations("status");
  const format = await getFormatter();
  const readiness = await getReadiness();
  const checkedAt = format.dateTime(new Date(), { timeStyle: "medium" });

  return (
    <div className="flex flex-col gap-6">
      <header className="flex flex-col gap-2">
        <h1 className="text-2xl font-semibold tracking-tight md:text-3xl">{t("title")}</h1>
        <p className="text-text-muted max-w-prose">{t("intro")}</p>
      </header>

      {readiness.kind === "unreachable" ? (
        <div
          role="status"
          className="rounded-ui border-border bg-danger-bg text-danger flex items-start gap-3 border p-4"
        >
          <CircleAlert aria-hidden="true" className="mt-0.5 size-5 shrink-0" />
          <p>{t("unreachable")}</p>
        </div>
      ) : (
        <section aria-labelledby="summary" className="flex flex-col gap-4">
          <p id="summary" role="status" className="flex items-center gap-2 text-lg font-medium">
            {readiness.ready ? (
              <CircleCheck aria-hidden="true" className="text-success size-5" />
            ) : (
              <CircleAlert aria-hidden="true" className="text-danger size-5" />
            )}
            {readiness.ready ? t("allUp") : t("someDown")}
          </p>

          <div className="rounded-ui border-border bg-surface overflow-hidden border">
            <table className="w-full text-left">
              <thead className="bg-surface-muted text-text-muted text-sm">
                <tr>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("dependency")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("state")}
                  </th>
                </tr>
              </thead>
              <tbody>
                {readiness.checks.map((check) => (
                  <tr key={check.name} className="border-border border-t">
                    <th scope="row" className="px-4 py-3 font-medium">
                      {t(`services.${isKnown(check.name) ? check.name : "unknown"}`)}
                    </th>
                    <td className="px-4 py-3">
                      <StatusBadge status={check.status} label={t(check.status)} />
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </section>
      )}

      <footer className="text-text-muted flex flex-col gap-1 text-sm">
        <p>{t("checkedAt", { time: checkedAt })}</p>
        {readiness.requestId ? (
          <p className="break-all">{t("requestId", { id: readiness.requestId })}</p>
        ) : null}
      </footer>
    </div>
  );
}
