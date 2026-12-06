import { FileText } from "lucide-react";
import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Card } from "@dhabok/ui/card";
import { RemoveDocument, UploadDocument } from "@/components/knowledge/document-actions";
import { apiGet, loadForPage } from "@/lib/server-api";
import type { KnowledgeList, WorkspaceView } from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("knowledge");
  return { title: t("title") };
}

export default async function KnowledgePage({ params }: { params: Promise<{ tenantId: string }> }) {
  const { tenantId } = await params;
  const t = await getTranslations("knowledge");
  const te = await getTranslations("errors");
  const format = await getFormatter();
  const here = `/orgs/${tenantId}/knowledge`;
  const workspaces = await loadForPage<WorkspaceView[]>(`/tenants/${tenantId}/workspaces`, here);
  const lists = workspaces.ok
    ? await Promise.all(
        workspaces.data.map(async (w) => ({
          workspace: w,
          res: await apiGet<KnowledgeList>(`/tenants/${tenantId}/workspaces/${w.id}/knowledge`),
        })),
      )
    : [];
  const notEnabled = lists.some((l) => !l.res.ok && l.res.error.code === "module_not_enabled");
  // Workspaces where the visitor may see documents.
  const visible = lists.filter((l) => l.res.ok || l.res.error.status !== 404);
  const first = visible.find((l) => l.res.ok)?.res;
  const usage = first?.ok ? first.data : null;
  const size = (bytes: number) =>
    bytes < 1024 * 1024
      ? t("kb", { n: format.number(Math.max(1, Math.round(bytes / 1024))) })
      : t("mb", { n: format.number(bytes / (1024 * 1024), { maximumFractionDigits: 1 }) });

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-2">
        <h1 className="text-xl font-semibold">{t("title")}</h1>
        <p className="text-text-muted max-w-prose">{t("intro")}</p>
        {usage ? (
          <p className="text-sm" data-testid="knowledge-usage">
            {t("usage", {
              used: size(usage.used_bytes),
              total: size(usage.rules.storage_mb_per_org * 1024 * 1024),
            })}
          </p>
        ) : null}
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
                  <UploadDocument
                    tenantId={tenantId}
                    workspaceId={workspace.id}
                    workspaceName={workspace.name}
                    rules={res.data.rules}
                  />
                ) : null}
                {res.data.documents.length === 0 ? (
                  <p className="text-text-muted">
                    {res.data.can_manage ? t("emptyCanUpload") : t("empty")}
                  </p>
                ) : (
                  <ul className="grid gap-3 md:grid-cols-2">
                    {res.data.documents.map((d) => (
                      <li key={d.id}>
                        <Card className="flex h-full flex-col gap-2">
                          <div className="flex items-start gap-3">
                            <FileText aria-hidden className="text-primary mt-0.5 size-5 shrink-0" />
                            <h3 className="min-w-0 font-semibold break-words">
                              <a
                                href={`/api/v1/tenants/${tenantId}/workspaces/${workspace.id}/knowledge/${d.id}/file`}
                                download
                                className="underline-offset-4 hover:underline"
                              >
                                {d.name}
                              </a>
                            </h3>
                          </div>
                          <p className="text-text-muted text-sm">
                            {d.file_type.toUpperCase()}
                            {" · "}
                            {size(d.size_bytes)}
                            {" · "}
                            {t("passages", { count: d.passage_count })}
                            {res.data.meaning_search
                              ? ` · ${d.meaning_ready ? t("meaningReady") : t("meaningPreparing")}`
                              : ""}
                          </p>
                          <p className="text-text-muted text-sm">
                            {t("addedBy", {
                              name: d.uploaded_by_name ?? t("formerMember"),
                              date: format.dateTime(new Date(d.created_at), {
                                dateStyle: "medium",
                              }),
                            })}
                          </p>
                          {res.data.can_manage ? (
                            <RemoveDocument
                              tenantId={tenantId}
                              workspaceId={workspace.id}
                              document={d}
                            />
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
