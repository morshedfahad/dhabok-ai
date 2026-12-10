import { CircleCheck, Circle } from "lucide-react";
import Link from "next/link";
import { getTranslations } from "next-intl/server";

import { type SetupStep, setupChecklist } from "@/lib/home";

/** "Finish setup": the first things an owner does, with links; hidden once all are done. */
export async function SetupChecklist({
  tenantId,
  done,
}: {
  tenantId: string;
  done: Partial<Record<SetupStep, boolean>>;
}) {
  const t = await getTranslations("orgHome.setup");
  const c = setupChecklist(done);
  if (c.finished === c.total) return null;
  const base = `/orgs/${tenantId}`;
  const href: Record<SetupStep, string> = {
    team: `${base}/workforce-setup`,
    knowledge: `${base}/knowledge`,
    goal: "#home-goal",
    invite: `${base}/members`,
    chat: `${base}/customer-chat`,
  };

  return (
    <section
      aria-labelledby="setup-title"
      className="rounded-ui border-border bg-surface flex flex-col gap-3 border p-4 md:p-5"
    >
      <div className="flex flex-wrap items-baseline justify-between gap-2">
        <h2 id="setup-title" className="text-lg font-semibold">
          {t("title")}
        </h2>
        <p className="text-text-muted text-sm">
          {t("progress", { done: c.finished, total: c.total })}
        </p>
      </div>
      <div
        className="bg-surface-muted h-2 overflow-hidden rounded-full"
        role="progressbar"
        aria-label={t("title")}
        aria-valuemin={0}
        aria-valuemax={c.total}
        aria-valuenow={c.finished}
      >
        <div className="bg-primary h-full" style={{ width: `${(c.finished / c.total) * 100}%` }} />
      </div>
      <ul className="flex flex-col gap-1">
        {c.steps.map((s) => (
          <li key={s.key}>
            {s.done ? (
              <p className="text-text-muted flex min-h-11 items-center gap-3">
                <CircleCheck aria-hidden="true" className="text-success size-5 shrink-0" />
                <span className="line-through">{t(`${s.key}.title`)}</span>
                <span className="sr-only">{t("done")}</span>
              </p>
            ) : (
              <Link
                href={href[s.key]}
                className="hover:bg-surface-muted rounded-ui -mx-2 flex min-h-11 items-start gap-3 px-2 py-2"
              >
                <Circle aria-hidden="true" className="text-primary mt-0.5 size-5 shrink-0" />
                <span className="flex flex-col">
                  <span className="font-medium">{t(`${s.key}.title`)}</span>
                  <span className="text-text-muted text-sm">{t(`${s.key}.why`)}</span>
                </span>
              </Link>
            )}
          </li>
        ))}
      </ul>
    </section>
  );
}
