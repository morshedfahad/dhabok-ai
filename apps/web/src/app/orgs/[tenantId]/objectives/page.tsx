import { Target } from "lucide-react";
import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Card } from "@dhabok/ui/card";
import { GoalSchedules } from "@/components/objectives/goal-schedules";
import { NewObjective } from "@/components/objectives/objective-actions";
import { WorkforceNav } from "@/components/objectives/workforce-nav";
import { apiGet, loadForPage } from "@/lib/server-api";
import type { GoalScheduleList, ObjectiveList, WorkspaceView } from "@/lib/types";

import { ObjectiveStatusLabel } from "./status";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("objectives");
  return { title: t("title") };
}

export default async function ObjectivesPage({
  params,
}: {
  params: Promise<{ tenantId: string }>;
}) {
  const { tenantId } = await params;
  const t = await getTranslations("objectives");
  const te = await getTranslations("errors");
  const format = await getFormatter();
  const here = `/orgs/${tenantId}/objectives`;
  const workspaces = await loadForPage<WorkspaceView[]>(`/tenants/${tenantId}/workspaces`, here);
  const lists = workspaces.ok
    ? await Promise.all(
        workspaces.data.map(async (w) => ({
          workspace: w,
          res: await apiGet<ObjectiveList>(`/tenants/${tenantId}/workspaces/${w.id}/objectives`),
          schedules: await apiGet<GoalScheduleList>(
            `/tenants/${tenantId}/workspaces/${w.id}/objective-schedules`,
          ),
        })),
      )
    : [];
  const notEnabled = lists.some((l) => !l.res.ok && l.res.error.code === "module_not_enabled");
  const visible = lists.filter((l) => l.res.ok || l.res.error.status !== 404);

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-3">
        <h1 className="text-xl font-semibold">{t("title")}</h1>
        <p className="text-text-muted max-w-prose">{t("intro")}</p>
        <WorkforceNav tenantId={tenantId} current="goals" />
      </div>
      {!workspaces.ok ? (
        <Alert tone="danger">{te("generic")}</Alert>
      ) : notEnabled ? (
        <Alert tone="info">
          {t("notEnabled")}{" "}
          <Link href={`/orgs/${tenantId}/modules`} className="underline underline-offset-4">
            {t("seeModules")}
          </Link>
        </Alert>
      ) : visible.length === 0 ? (
        <p className="text-text-muted">{t("noWorkspaces")}</p>
      ) : (
        visible.map(({ workspace, res, schedules }) => (
          <section
            key={workspace.id}
            aria-labelledby={`ws-${workspace.id}`}
            className="flex flex-col gap-3"
          >
            <h2 id={`ws-${workspace.id}`} className="text-lg font-semibold break-words">
              {workspace.name}
            </h2>
            {!res.ok ? (
              <Alert tone="danger">{te("generic")}</Alert>
            ) : (
              <>
                {res.data.can_run ? (
                  <details className="group">
                    <summary className="text-primary cursor-pointer font-medium">
                      {t("newInWorkspace", { workspace: workspace.name })}
                    </summary>
                    <Card className="mt-3">
                      <NewObjective tenantId={tenantId} workspaceId={workspace.id} />
                    </Card>
                  </details>
                ) : null}
                {schedules.ok ? (
                  <GoalSchedules
                    tenantId={tenantId}
                    workspaceId={workspace.id}
                    list={schedules.data}
                  />
                ) : null}
                {res.data.objectives.length === 0 ? (
                  <p className="text-text-muted">
                    {res.data.can_run ? t("emptyCanRun") : t("empty")}
                  </p>
                ) : (
                  <ul className="flex flex-col gap-3">
                    {res.data.objectives.map((o) => (
                      <li key={o.id}>
                        <Card className="flex flex-col gap-2">
                          <div className="flex items-start gap-3">
                            <Target aria-hidden className="text-primary mt-0.5 size-5 shrink-0" />
                            <h3 className="line-clamp-2 font-semibold break-words">
                              <Link
                                href={`/orgs/${tenantId}/objectives/${workspace.id}/${o.id}`}
                                className="underline-offset-4 hover:underline"
                              >
                                {o.goal}
                              </Link>
                            </h3>
                          </div>
                          <p className="text-sm">
                            <ObjectiveStatusLabel status={o.status} />
                            {" · "}
                            {format.dateTime(new Date(o.created_at), {
                              dateStyle: "medium",
                              timeStyle: "short",
                            })}
                          </p>
                        </Card>
                      </li>
                    ))}
                  </ul>
                )}
              </>
            )}
          </section>
        ))
      )}
    </div>
  );
}
