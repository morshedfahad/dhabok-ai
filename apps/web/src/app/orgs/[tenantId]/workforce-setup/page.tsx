import type { Metadata } from "next";
import Link from "next/link";
import { getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { WorkforceNav } from "@/components/objectives/workforce-nav";
import { WorkforceSetup, type SetupWorkspace } from "@/components/workforce/workforce-setup";
import { apiGet, loadForPage } from "@/lib/server-api";
import type { DepartmentList, DepartmentTemplateChoice, WorkspaceView } from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("workforceSetup");
  return { title: t("title") };
}

export default async function WorkforceSetupPage({
  params,
}: {
  params: Promise<{ tenantId: string }>;
}) {
  const { tenantId } = await params;
  const t = await getTranslations("workforceSetup");
  const te = await getTranslations("errors");
  const here = `/orgs/${tenantId}/workforce-setup`;
  const [workspaces, templates] = await Promise.all([
    loadForPage<WorkspaceView[]>(`/tenants/${tenantId}/workspaces`, here),
    apiGet<DepartmentTemplateChoice[]>(`/tenants/${tenantId}/department-templates`),
  ]);
  const lists = workspaces.ok
    ? await Promise.all(
        workspaces.data.map(async (w) => ({
          workspace: w,
          res: await apiGet<DepartmentList>(`/tenants/${tenantId}/workspaces/${w.id}/departments`),
        })),
      )
    : [];
  const notEnabled =
    (!templates.ok && templates.error.code === "module_not_enabled") ||
    lists.some((l) => !l.res.ok && l.res.error.code === "module_not_enabled");
  const usable: SetupWorkspace[] = lists.flatMap(({ workspace, res }) =>
    res.ok && res.data.can_manage
      ? [
          {
            id: workspace.id,
            name: workspace.name,
            canBuildTeam: res.data.can_build_team,
            existing: res.data.departments.map((d) => d.name.toLowerCase()),
          },
        ]
      : [],
  );

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-3">
        <h1 className="text-xl font-semibold">{t("title")}</h1>
        <p className="text-text-muted max-w-prose">{t("intro")}</p>
        <WorkforceNav tenantId={tenantId} current="setup" />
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
      ) : !templates.ok ? (
        <Alert tone="danger">{te("generic")}</Alert>
      ) : usable.length === 0 ? (
        <p className="text-text-muted">{t("cannotManage")}</p>
      ) : templates.data.length === 0 ? (
        <p className="text-text-muted">{t("noTemplates")}</p>
      ) : (
        <div className="max-w-3xl">
          <WorkforceSetup tenantId={tenantId} workspaces={usable} templates={templates.data} />
        </div>
      )}
    </div>
  );
}
