import type { Metadata } from "next";
import { getTranslations } from "next-intl/server";

import { AddTeamMemberForm, CreateTeamForm } from "@/components/orgs/forms";
import { Alert } from "@/components/ui/alert";
import { Card } from "@/components/ui/card";
import { apiGet, loadForPage } from "@/lib/server-api";
import type { MemberView, TeamView, WorkspaceView } from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata({
  params,
}: {
  params: Promise<{ tenantId: string; workspaceId: string }>;
}): Promise<Metadata> {
  const { tenantId, workspaceId } = await params;
  const res = await apiGet<WorkspaceView>(`/tenants/${tenantId}/workspaces/${workspaceId}`);
  const t = await getTranslations("orgs");
  return { title: res.ok ? res.data.name : t("workspace") };
}

export default async function WorkspacePage({
  params,
}: {
  params: Promise<{ tenantId: string; workspaceId: string }>;
}) {
  const { tenantId, workspaceId } = await params;
  const t = await getTranslations("orgs");
  const te = await getTranslations("errors");
  const here = `/orgs/${tenantId}/workspaces/${workspaceId}`;
  const [workspace, teams, members] = await Promise.all([
    loadForPage<WorkspaceView>(`/tenants/${tenantId}/workspaces/${workspaceId}`, here),
    loadForPage<TeamView[]>(`/tenants/${tenantId}/workspaces/${workspaceId}/teams`, here),
    apiGet<MemberView[]>(`/tenants/${tenantId}/members`),
  ]);
  const people = members.ok ? members.data : [];
  const byId = new Map(people.map((m) => [m.membership_id, m]));

  return (
    <div className="flex flex-col gap-6">
      <h1 className="text-xl font-semibold break-words">
        {workspace.ok ? workspace.data.name : t("workspace")}
      </h1>

      <section aria-labelledby="teams-title" className="flex flex-col gap-4">
        <h2 id="teams-title" className="text-lg font-semibold">
          {t("teams")}
        </h2>
        {!teams.ok ? (
          <Alert tone="danger">{te("generic")}</Alert>
        ) : teams.data.length === 0 ? (
          <p className="text-text-muted">{t("noTeams")}</p>
        ) : (
          <ul className="flex flex-col gap-3">
            {teams.data.map((team) => (
              <li
                key={team.id}
                className="rounded-ui border-border bg-surface flex flex-col gap-3 border p-4"
              >
                <h3 className="font-semibold break-words">{team.name}</h3>
                {team.member_ids.length === 0 ? (
                  <p className="text-text-muted text-sm">{t("teamEmpty")}</p>
                ) : (
                  <ul className="flex flex-wrap gap-2 text-sm">
                    {team.member_ids.map((id) => (
                      <li key={id} className="bg-surface-muted rounded-full px-3 py-1">
                        {byId.get(id)?.display_name ?? t("member")}
                      </li>
                    ))}
                  </ul>
                )}
                <AddTeamMemberForm
                  tenantId={tenantId}
                  workspaceId={workspaceId}
                  teamId={team.id}
                  teamName={team.name}
                  candidates={people.filter((m) => !team.member_ids.includes(m.membership_id))}
                />
              </li>
            ))}
          </ul>
        )}
      </section>

      <Card>
        <h2 className="mb-4 text-lg font-semibold">{t("newTeam")}</h2>
        <CreateTeamForm tenantId={tenantId} workspaceId={workspaceId} />
      </Card>
    </div>
  );
}
