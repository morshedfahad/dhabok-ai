import { ChevronRight, FolderKanban } from "lucide-react";
import type { Metadata } from "next";
import Link from "next/link";
import { getTranslations } from "next-intl/server";

import { CreateWorkspaceForm } from "@/components/orgs/forms";
import { Alert } from "@/components/ui/alert";
import { Card } from "@/components/ui/card";
import { loadForPage } from "@/lib/server-api";
import type { TenantView, WorkspaceView } from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("orgs");
  return { title: t("tabOverview") };
}

export default async function OrgOverviewPage({
  params,
}: {
  params: Promise<{ tenantId: string }>;
}) {
  const { tenantId } = await params;
  const t = await getTranslations("orgs");
  const te = await getTranslations("errors");
  const here = `/orgs/${tenantId}`;
  const [org, workspaces] = await Promise.all([
    loadForPage<TenantView>(`/tenants/${tenantId}`, here),
    loadForPage<WorkspaceView[]>(`/tenants/${tenantId}/workspaces`, here),
  ]);
  const isOwner = org.ok && org.data.my_roles.includes("tenant_owner");

  return (
    <div className="flex flex-col gap-6">
      <h1 className="text-xl font-semibold">{t("workspaces")}</h1>
      {!workspaces.ok ? (
        <Alert tone="danger">{te("generic")}</Alert>
      ) : (
        <ul className="grid gap-3 md:grid-cols-2">
          {workspaces.data.map((ws) => (
            <li key={ws.id}>
              <Link
                href={`${here}/workspaces/${ws.id}`}
                className="rounded-ui border-border bg-surface hover:bg-surface-muted flex items-center gap-4 border p-4"
              >
                <FolderKanban aria-hidden="true" className="text-primary size-6 shrink-0" />
                <span className="flex min-w-0 flex-1 flex-col">
                  <span className="truncate font-semibold">{ws.name}</span>
                  {ws.is_default ? (
                    <span className="text-text-muted text-sm">{t("defaultWorkspace")}</span>
                  ) : null}
                </span>
                <ChevronRight aria-hidden="true" className="text-text-muted size-5 shrink-0" />
              </Link>
            </li>
          ))}
        </ul>
      )}
      {isOwner ? (
        <Card>
          <h2 className="mb-4 text-lg font-semibold">{t("newWorkspace")}</h2>
          <CreateWorkspaceForm tenantId={tenantId} />
        </Card>
      ) : null}
    </div>
  );
}
