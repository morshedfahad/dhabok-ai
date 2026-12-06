import { Plus, Workflow } from "lucide-react";
import type { Metadata } from "next";
import Link from "next/link";
import { getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { buttonVariants } from "@dhabok/ui/button";
import { Card } from "@dhabok/ui/card";
import { apiGet, loadForPage } from "@/lib/server-api";
import type { WorkflowList, WorkspaceView } from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("workflows");
  return { title: t("title") };
}

export default async function WorkflowsPage({ params }: { params: Promise<{ tenantId: string }> }) {
  const { tenantId } = await params;
  const t = await getTranslations("workflows");
  const te = await getTranslations("errors");
  const here = `/orgs/${tenantId}/workflows`;
  const workspaces = await loadForPage<WorkspaceView[]>(`/tenants/${tenantId}/workspaces`, here);
  const lists = workspaces.ok
    ? await Promise.all(
        workspaces.data.map(async (w) => ({
          workspace: w,
          res: await apiGet<WorkflowList>(`/tenants/${tenantId}/workspaces/${w.id}/workflows`),
        })),
      )
    : [];
  const notEnabled = lists.some((l) => !l.res.ok && l.res.error.code === "module_not_enabled");
  const visible = lists.filter((l) => l.res.ok || l.res.error.status !== 404);

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-2">
        <h1 className="text-xl font-semibold">{t("title")}</h1>
        <p className="text-text-muted max-w-prose">{t("intro")}</p>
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
        visible.map(({ workspace, res }) => (
          <section
            key={workspace.id}
            aria-labelledby={`ws-${workspace.id}`}
            className="flex flex-col gap-3"
          >
            <div className="flex flex-wrap items-center justify-between gap-3">
              <h2 id={`ws-${workspace.id}`} className="text-lg font-semibold break-words">
                {workspace.name}
              </h2>
              {res.ok && res.data.can_manage ? (
                <Link
                  href={`/orgs/${tenantId}/workflows/new?workspace=${workspace.id}`}
                  aria-label={t("newInWorkspace", { workspace: workspace.name })}
                  className={buttonVariants()}
                >
                  <Plus aria-hidden className="size-4" />
                  {t("new")}
                </Link>
              ) : null}
            </div>
            {!res.ok ? (
              <Alert tone="danger">{te("generic")}</Alert>
            ) : res.data.workflows.length === 0 ? (
              <p className="text-text-muted">
                {res.data.can_manage ? t("emptyCanCreate") : t("empty")}
              </p>
            ) : (
              <ul className="grid gap-3 md:grid-cols-2">
                {res.data.workflows.map((w) => (
                  <li key={w.id}>
                    <Card className="flex h-full flex-col gap-2">
                      <div className="flex items-start gap-3">
                        <Workflow aria-hidden className="text-primary mt-0.5 size-5 shrink-0" />
                        <h3 className="font-semibold break-words">
                          <Link
                            href={`/orgs/${tenantId}/workflows/${workspace.id}/${w.id}`}
                            className="underline-offset-4 hover:underline"
                          >
                            {w.name}
                          </Link>
                        </h3>
                      </div>
                      {w.description ? (
                        <p className="text-text-muted text-sm break-words">{w.description}</p>
                      ) : null}
                      <p className="text-sm">
                        {t("stepsLine", { count: w.steps.length })}
                        {" · "}
                        {t("versionLine", { version: w.version })}
                      </p>
                    </Card>
                  </li>
                ))}
              </ul>
            )}
          </section>
        ))
      )}
    </div>
  );
}
