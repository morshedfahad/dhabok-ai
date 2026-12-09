import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getLocale, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Card } from "@dhabok/ui/card";
import { NewTextArtifact, UploadArtifact } from "@/components/artifacts/artifact-actions";
import { WorkforceNav } from "@/components/objectives/workforce-nav";
import { formatBytes } from "@/lib/bytes";
import { apiGet, loadForPage } from "@/lib/server-api";
import type { ArtifactList, WorkspaceView } from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("artifacts");
  return { title: t("title") };
}

export default async function ArtifactsPage({
  params,
  searchParams,
}: {
  params: Promise<{ tenantId: string }>;
  searchParams: Promise<{ archived?: string }>;
}) {
  const { tenantId } = await params;
  const archived = (await searchParams).archived === "1";
  const t = await getTranslations("artifacts");
  const te = await getTranslations("errors");
  const format = await getFormatter();
  const locale = await getLocale();
  const here = `/orgs/${tenantId}/artifacts`;
  const workspaces = await loadForPage<WorkspaceView[]>(`/tenants/${tenantId}/workspaces`, here);
  const lists = workspaces.ok
    ? await Promise.all(
        workspaces.data.map(async (w) => ({
          workspace: w,
          res: await apiGet<ArtifactList>(
            `/tenants/${tenantId}/workspaces/${w.id}/artifacts${archived ? "?archived=true" : ""}`,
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
        <WorkforceNav tenantId={tenantId} current="artifacts" />
        <Link
          href={archived ? here : `${here}?archived=1`}
          className="text-primary w-fit text-sm underline-offset-4 hover:underline"
        >
          {archived ? t("hideArchived") : t("showArchived")}
        </Link>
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
                      {t("add")}
                    </summary>
                    <Card className="mt-3 flex flex-col gap-6">
                      <UploadArtifact
                        tenantId={tenantId}
                        workspaceId={workspace.id}
                        maxMb={res.data.max_file_mb}
                      />
                      <NewTextArtifact tenantId={tenantId} workspaceId={workspace.id} />
                    </Card>
                  </details>
                ) : null}
                {res.data.artifacts.length === 0 ? (
                  <p className="text-text-muted">{t("empty")}</p>
                ) : (
                  <ul className="flex flex-col gap-2">
                    {res.data.artifacts.map((a) => (
                      <li key={a.id}>
                        <Card className="flex flex-col gap-1">
                          <Link
                            href={`/orgs/${tenantId}/artifacts/${workspace.id}/${a.id}`}
                            className="text-primary w-fit font-medium break-words underline-offset-4 hover:underline"
                          >
                            {a.name}
                          </Link>
                          <p className="text-text-muted text-sm break-words">
                            {[
                              a.category,
                              t("versionShort", { version: a.current_version }),
                              formatBytes(a.size_bytes, locale),
                              a.agent_name ? t("byAgent", { name: a.agent_name }) : null,
                              format.dateTime(new Date(a.updated_at), {
                                dateStyle: "medium",
                                timeStyle: "short",
                              }),
                              a.status === "archived" ? t("archived") : null,
                            ]
                              .filter(Boolean)
                              .join(" · ")}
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
