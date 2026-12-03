import type { Metadata } from "next";
import { getFormatter, getTranslations } from "next-intl/server";

import { InviteForm, RevokeInvitationButton } from "@/components/orgs/forms";
import { Alert } from "@dhabok/ui/alert";
import { ScrollRegion } from "@dhabok/ui/scroll-region";
import { Card } from "@dhabok/ui/card";
import { loose } from "@dhabok/ui/i18n-dynamic";
import { invitableRoles, roleLabel } from "@/lib/roles";
import { apiGet, loadForPage } from "@/lib/server-api";
import type { AssignableRole, InvitationView, MemberView, WorkspaceView } from "@/lib/types";

export const dynamic = "force-dynamic";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("orgs");
  return { title: t("tabMembers") };
}

export default async function MembersPage({ params }: { params: Promise<{ tenantId: string }> }) {
  const { tenantId } = await params;
  const t = await getTranslations("orgs");
  const tr = loose(await getTranslations("roles"));
  const te = await getTranslations("errors");
  const format = await getFormatter();
  const here = `/orgs/${tenantId}/members`;

  const [members, workspaces, invitations, catalog] = await Promise.all([
    loadForPage<MemberView[]>(`/tenants/${tenantId}/members`, here),
    loadForPage<WorkspaceView[]>(`/tenants/${tenantId}/workspaces`, here),
    // Only people who can invite may see pending invitations; others get 403.
    apiGet<InvitationView[]>(`/tenants/${tenantId}/invitations`),
    // Roles come from the database, so roles added later appear here too.
    apiGet<AssignableRole[]>("/roles"),
  ]);
  const wsName = new Map(workspaces.ok ? workspaces.data.map((w) => [w.id, w.name]) : []);
  const role = (key: string) => roleLabel(tr, key);
  const scope = (id?: string | null) => (id ? (wsName.get(id) ?? t("workspace")) : t("wholeOrg"));
  const canInvite = invitations.ok;

  return (
    <div className="flex flex-col gap-8">
      <section aria-labelledby="members-title" className="flex flex-col gap-4">
        <h1 id="members-title" className="text-xl font-semibold">
          {t("members")}
        </h1>
        {!members.ok ? (
          <Alert tone="danger">{te("generic")}</Alert>
        ) : (
          <ScrollRegion labelledBy="members-title">
            <table className="w-full min-w-[36rem] text-left">
              <thead className="bg-surface-muted text-text-muted text-sm">
                <tr>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("name")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("roles")}
                  </th>
                  <th scope="col" className="px-4 py-3 font-medium">
                    {t("status")}
                  </th>
                </tr>
              </thead>
              <tbody>
                {members.data.map((m) => (
                  <tr key={m.membership_id} className="border-border border-t align-top">
                    <th scope="row" className="px-4 py-3 font-normal">
                      <span className="block font-medium">{m.display_name}</span>
                      <span className="text-text-muted block text-sm break-all">{m.email}</span>
                    </th>
                    <td className="px-4 py-3 text-sm">
                      <ul className="flex flex-col gap-1">
                        {m.roles.map((b) => (
                          <li key={`${b.role}-${b.workspace_id ?? "org"}`}>
                            {role(b.role)}{" "}
                            <span className="text-text-muted">· {scope(b.workspace_id)}</span>
                          </li>
                        ))}
                      </ul>
                    </td>
                    <td className="px-4 py-3 text-sm">
                      {m.status === "active" ? t("statusActive") : t("statusSuspended")}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </ScrollRegion>
        )}
      </section>

      {canInvite ? (
        <>
          <section aria-labelledby="pending-title" className="flex flex-col gap-4">
            <h2 id="pending-title" className="text-xl font-semibold">
              {t("pendingInvitations")}
            </h2>
            {invitations.data.length === 0 ? (
              <p className="text-text-muted">{t("noInvitations")}</p>
            ) : (
              <ul className="flex flex-col gap-3">
                {invitations.data.map((inv) => (
                  <li
                    key={inv.id}
                    className="rounded-ui border-border bg-surface flex flex-col gap-3 border p-4 md:flex-row md:items-center md:justify-between"
                  >
                    <div className="min-w-0">
                      <p className="font-medium break-all">{inv.email}</p>
                      <p className="text-text-muted text-sm">
                        {role(inv.role)} · {scope(inv.workspace_id)} ·{" "}
                        {t("expires", {
                          date: format.dateTime(new Date(inv.expires_at), { dateStyle: "medium" }),
                        })}
                      </p>
                    </div>
                    <RevokeInvitationButton
                      tenantId={tenantId}
                      invitationId={inv.id}
                      email={inv.email}
                    />
                  </li>
                ))}
              </ul>
            )}
          </section>

          <Card>
            <h2 className="mb-4 text-lg font-semibold">{t("inviteTitle")}</h2>
            <InviteForm
              tenantId={tenantId}
              roles={invitableRoles(catalog.ok ? catalog.data : [])}
              workspaces={workspaces.ok ? workspaces.data : []}
            />
          </Card>
        </>
      ) : null}
    </div>
  );
}
