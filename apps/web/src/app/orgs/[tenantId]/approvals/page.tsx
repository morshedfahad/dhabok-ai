import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getLocale, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Card } from "@dhabok/ui/card";
import { ApprovalActions } from "@/components/objectives/objective-actions";
import { WorkforceNav } from "@/components/objectives/workforce-nav";
import { apiGet, loadForPage } from "@/lib/server-api";
import type { ApprovalInbox, WorkspaceView } from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("approvalsCenter");
  return { title: t("title") };
}

export default async function ApprovalsPage({ params }: { params: Promise<{ tenantId: string }> }) {
  const { tenantId } = await params;
  const t = await getTranslations("approvalsCenter");
  const te = await getTranslations("errors");
  const format = await getFormatter();
  const locale = await getLocale();
  const here = `/orgs/${tenantId}/approvals`;
  const workspaces = await loadForPage<WorkspaceView[]>(`/tenants/${tenantId}/workspaces`, here);
  const lists = workspaces.ok
    ? await Promise.all(
        workspaces.data.map(async (w) => ({
          workspace: w,
          res: await apiGet<ApprovalInbox>(`/tenants/${tenantId}/workspaces/${w.id}/approvals`),
        })),
      )
    : [];
  const notEnabled = lists.some((l) => !l.res.ok && l.res.error.code === "module_not_enabled");
  const visible = lists.filter((l) => l.res.ok || l.res.error.status !== 404);
  const total = visible.reduce((n, l) => n + (l.res.ok ? l.res.data.items.length : 0), 0);

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-3">
        <h1 className="text-xl font-semibold">{t("title")}</h1>
        <p className="text-text-muted max-w-prose">{t("intro")}</p>
        <WorkforceNav tenantId={tenantId} current="approvals" />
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
      ) : total === 0 ? (
        <p className="text-text-muted">{t("empty")}</p>
      ) : (
        visible.map(({ workspace, res }) =>
          !res.ok ? (
            <Alert key={workspace.id} tone="danger">
              {te("generic")}
            </Alert>
          ) : res.data.items.length === 0 ? null : (
            <section
              key={workspace.id}
              aria-labelledby={`ws-${workspace.id}`}
              className="flex flex-col gap-3"
            >
              <h2 id={`ws-${workspace.id}`} className="text-lg font-semibold break-words">
                {workspace.name}
              </h2>
              <ul className="flex flex-col gap-3">
                {res.data.items.map((item) => (
                  <li key={item.approval.id}>
                    <Card className="flex flex-col gap-2">
                      <p className="font-medium break-words">
                        {item.approval.tool_name[locale] ??
                          item.approval.tool_name.en ??
                          item.approval.tool_key}
                        <span className="text-text-muted font-normal"> · {item.task_title}</span>
                      </p>
                      <Link
                        href={`/orgs/${tenantId}/objectives/${workspace.id}/${item.objective_id}`}
                        className="text-primary line-clamp-2 w-fit text-sm break-words underline-offset-4 hover:underline"
                      >
                        {item.goal}
                      </Link>
                      <pre className="bg-surface-muted overflow-x-auto rounded-md p-2 text-xs whitespace-pre-wrap">
                        {JSON.stringify(item.approval.arguments, null, 2)}
                      </pre>
                      <p className="text-text-muted text-xs">
                        {t("expires", {
                          at: format.dateTime(new Date(item.approval.expires_at), {
                            dateStyle: "medium",
                            timeStyle: "short",
                          }),
                        })}
                      </p>
                      {item.can_decide ? (
                        <ApprovalActions
                          tenantId={tenantId}
                          workspaceId={workspace.id}
                          objectiveId={item.objective_id}
                          approval={item.approval}
                        />
                      ) : (
                        <p className="text-text-muted text-sm">{t("notYours")}</p>
                      )}
                    </Card>
                  </li>
                ))}
              </ul>
            </section>
          ),
        )
      )}
    </div>
  );
}
