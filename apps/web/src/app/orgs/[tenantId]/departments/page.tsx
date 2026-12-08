import type { Metadata } from "next";
import Link from "next/link";
import { getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Card } from "@dhabok/ui/card";
import { EditDepartment, NewDepartment } from "@/components/departments/department-forms";
import { OrgChart } from "@/components/departments/org-chart";
import { WorkforceNav } from "@/components/objectives/workforce-nav";
import { apiGet, loadForPage } from "@/lib/server-api";
import type {
  AgentList,
  DepartmentList,
  DepartmentTemplateChoice,
  WorkspaceView,
} from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("departments");
  return { title: t("title") };
}

export default async function DepartmentsPage({
  params,
}: {
  params: Promise<{ tenantId: string }>;
}) {
  const { tenantId } = await params;
  const t = await getTranslations("departments");
  const te = await getTranslations("errors");
  const here = `/orgs/${tenantId}/departments`;
  const workspaces = await loadForPage<WorkspaceView[]>(`/tenants/${tenantId}/workspaces`, here);
  const lists = workspaces.ok
    ? await Promise.all(
        workspaces.data.map(async (w) => {
          const res = await apiGet<DepartmentList>(
            `/tenants/${tenantId}/workspaces/${w.id}/departments`,
          );
          const agents =
            res.ok && res.data.can_manage
              ? await apiGet<AgentList>(`/tenants/${tenantId}/workspaces/${w.id}/agents`)
              : null;
          return { workspace: w, res, agents: agents?.ok ? agents.data.agents : [] };
        }),
      )
    : [];
  const templates = await apiGet<DepartmentTemplateChoice[]>(
    `/tenants/${tenantId}/department-templates`,
  );
  const notEnabled = lists.some((l) => !l.res.ok && l.res.error.code === "module_not_enabled");
  const visible = lists.filter((l) => l.res.ok || l.res.error.status !== 404);

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-3">
        <h1 className="text-xl font-semibold">{t("title")}</h1>
        <p className="text-text-muted max-w-prose">{t("intro")}</p>
        <WorkforceNav tenantId={tenantId} current="departments" />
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
        visible.map(({ workspace, res, agents }) => (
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
                {res.data.can_manage ? (
                  <details className="group">
                    <summary className="text-primary cursor-pointer font-medium">
                      {t("new")}
                    </summary>
                    <Card className="mt-3 flex flex-col gap-3">
                      <p className="text-text-muted text-sm">
                        {t("limit", { max: res.data.max_per_workspace })}
                      </p>
                      <NewDepartment
                        tenantId={tenantId}
                        workspaceId={workspace.id}
                        templates={templates.ok ? templates.data : []}
                        canBuildTeam={res.data.can_build_team}
                      />
                    </Card>
                  </details>
                ) : null}
                {res.data.departments.length === 0 ? (
                  <p className="text-text-muted">
                    {res.data.can_manage ? t("emptyCanManage") : t("empty")}
                  </p>
                ) : (
                  <ul className="grid gap-4 lg:grid-cols-2">
                    {res.data.departments.map((d) => (
                      <li key={d.id}>
                        <Card className="flex h-full flex-col gap-3">
                          <div className="flex flex-wrap items-baseline justify-between gap-2">
                            <h3 className="text-lg font-semibold break-words">{d.name}</h3>
                            {d.status === "archived" ? (
                              <span className="rounded-ui bg-surface-muted px-2 py-0.5 text-sm">
                                {t("archived")}
                              </span>
                            ) : null}
                          </div>
                          {d.description ? (
                            <p className="text-text-muted text-sm break-words whitespace-pre-wrap">
                              {d.description}
                            </p>
                          ) : null}
                          {d.responsibilities ? (
                            <div className="text-sm">
                              <p className="font-medium">{t("responsibilities")}</p>
                              <p className="break-words whitespace-pre-wrap">
                                {d.responsibilities}
                              </p>
                            </div>
                          ) : null}
                          <p className="text-sm">
                            {t("stats", {
                              members: d.members.length,
                              done: d.tasks_done_30d,
                              open: d.tasks_open,
                            })}
                          </p>
                          {d.members.length > 0 ? (
                            <div className="flex flex-col gap-2">
                              <p className="text-sm font-medium">{t("orgChart")}</p>
                              <OrgChart
                                members={d.members}
                                leadLabel={t("leads")}
                                agentHref={(a) => `/orgs/${tenantId}/agents/${workspace.id}/${a}`}
                              />
                            </div>
                          ) : (
                            <p className="text-text-muted text-sm">{t("noMembers")}</p>
                          )}
                          {res.data.can_manage ? (
                            <details>
                              <summary className="text-primary w-fit cursor-pointer text-sm font-medium underline-offset-4 hover:underline">
                                {t("edit", { name: d.name })}
                              </summary>
                              <div className="mt-4">
                                <EditDepartment
                                  tenantId={tenantId}
                                  workspaceId={workspace.id}
                                  department={d}
                                  agents={agents.map((a) => ({ id: a.id, name: a.name }))}
                                />
                              </div>
                            </details>
                          ) : null}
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
