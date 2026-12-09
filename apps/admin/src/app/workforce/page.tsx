import { Card, PageHeader } from "@dhabok/ui/card";
import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getTranslations } from "next-intl/server";

import { LoadFailed, NoPermission } from "@/components/list-tools";
import { WorkforceSettingsForm } from "@/components/workforce/workforce-settings-form";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { MemoryUsage, WorkforceRuntime, WorkforceSettings } from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("workforce");
  return { title: t("title") };
}

function Counts({ label, counts }: { label: string; counts: Record<string, number> }) {
  const entries = Object.entries(counts).sort((a, b) => b[1] - a[1]);
  return (
    <div className="flex flex-col gap-1">
      <h3 className="font-medium">{label}</h3>
      {entries.length === 0 ? (
        <p className="text-text-muted text-sm">—</p>
      ) : (
        <dl className="grid grid-cols-[1fr_auto] gap-x-4 text-sm">
          {entries.map(([k, n]) => (
            <div key={k} className="contents">
              <dt className="break-words">{k.replaceAll("_", " ")}</dt>
              <dd className="text-right tabular-nums">{n}</dd>
            </div>
          ))}
        </dl>
      )}
    </div>
  );
}

export default async function WorkforcePage() {
  const staff = await requireStaff("/workforce");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("workforce");
  const format = await getFormatter();
  const canSettings = can(staff, P.settingsRead);
  const canRuntime = can(staff, P.monitoringRead);
  const canMemory = can(staff, P.aiRead);
  if (!canSettings && !canRuntime && !canMemory) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }
  const [settings, runtime, memory] = await Promise.all([
    canSettings ? apiGet<WorkforceSettings>("/admin/workforce/settings") : null,
    canRuntime ? apiGet<WorkforceRuntime>("/admin/workforce/runtime") : null,
    canMemory ? apiGet<MemoryUsage[]>("/admin/workforce/memory") : null,
  ]);
  const n = (v: number) => format.number(v, { maximumFractionDigits: 2 });

  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={t("title")} intro={t("intro")} />

      {runtime ? (
        runtime.ok ? (
          <Card className="flex flex-col gap-4">
            <h2 className="text-lg font-semibold">{t("runtime")}</h2>
            <p className="text-text-muted text-sm">{t("runtimeIntro")}</p>
            <dl className="grid gap-4 sm:grid-cols-4">
              {(
                [
                  ["sessionsRunning", n(runtime.data.sessions_running)],
                  ["approvalsPending", n(runtime.data.approvals_pending)],
                  ["avgTask", t("seconds", { n: n(runtime.data.avg_task_seconds) })],
                  ["credits", n(runtime.data.credits_30d)],
                ] as const
              ).map(([k, v]) => (
                <div key={k} className="flex flex-col">
                  <dt className="text-text-muted text-sm">{t(k)}</dt>
                  <dd className="text-xl font-semibold tabular-nums">{v}</dd>
                </div>
              ))}
            </dl>
            <div className="grid gap-6 sm:grid-cols-3">
              <Counts label={t("goals")} counts={runtime.data.objectives_by_status} />
              <Counts label={t("tasks")} counts={runtime.data.tasks_by_state} />
              <Counts label={t("failures")} counts={runtime.data.failures_by_error} />
            </div>
            <h3 className="font-medium">{t("topOrgs")}</h3>
            {runtime.data.top_orgs.length === 0 ? (
              <p className="text-text-muted text-sm">{t("noUse")}</p>
            ) : (
              <div className="overflow-x-auto">
                <table className="w-full text-sm">
                  <thead>
                    <tr className="text-text-muted text-left">
                      <th className="py-1 pr-4 font-medium">{t("organization")}</th>
                      <th className="py-1 pr-4 text-right font-medium">{t("goals")}</th>
                      <th className="py-1 pr-4 text-right font-medium">{t("tasks")}</th>
                      <th className="py-1 text-right font-medium">{t("credits")}</th>
                    </tr>
                  </thead>
                  <tbody>
                    {runtime.data.top_orgs.map((o) => (
                      <tr key={o.tenant_id} className="border-border border-t">
                        <td className="py-1 pr-4 break-words">
                          <Link
                            href={`/organizations/${o.tenant_id}`}
                            className="text-primary underline-offset-4 hover:underline"
                          >
                            {o.name}
                          </Link>
                        </td>
                        <td className="py-1 pr-4 text-right tabular-nums">{n(o.objectives)}</td>
                        <td className="py-1 pr-4 text-right tabular-nums">{n(o.tasks)}</td>
                        <td className="py-1 text-right tabular-nums">{n(o.credits)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </Card>
        ) : (
          <LoadFailed />
        )
      ) : null}

      {settings ? (
        settings.ok ? (
          <Card className="flex max-w-2xl flex-col gap-4">
            <h2 className="text-lg font-semibold">{t("limits")}</h2>
            <WorkforceSettingsForm
              settings={settings.data}
              canManage={can(staff, P.settingsManage)}
            />
          </Card>
        ) : (
          <LoadFailed />
        )
      ) : null}

      {memory ? (
        memory.ok ? (
          <Card className="flex flex-col gap-4">
            <h2 className="text-lg font-semibold">{t("memory")}</h2>
            <p className="text-text-muted text-sm">{t("memoryIntro")}</p>
            {memory.data.length === 0 ? (
              <p className="text-text-muted text-sm">{t("noMemory")}</p>
            ) : (
              <div className="overflow-x-auto">
                <table className="w-full text-sm">
                  <thead>
                    <tr className="text-text-muted text-left">
                      <th className="py-1 pr-4 font-medium">{t("organization")}</th>
                      <th className="py-1 pr-4 text-right font-medium">{t("agents")}</th>
                      <th className="py-1 pr-4 text-right font-medium">{t("notes")}</th>
                      <th className="py-1 text-right font-medium">{t("characters")}</th>
                    </tr>
                  </thead>
                  <tbody>
                    {memory.data.map((m) => (
                      <tr key={m.tenant_id} className="border-border border-t">
                        <td className="py-1 pr-4 break-words">{m.tenant_name}</td>
                        <td className="py-1 pr-4 text-right tabular-nums">{n(m.agents)}</td>
                        <td className="py-1 pr-4 text-right tabular-nums">{n(m.memories)}</td>
                        <td className="py-1 text-right tabular-nums">{n(m.chars)}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </Card>
        ) : (
          <LoadFailed />
        )
      ) : null}
    </div>
  );
}
