import { Card, PageHeader } from "@dhabok/ui/card";
import type { Metadata } from "next";
import Link from "next/link";
import { notFound } from "next/navigation";
import { getFormatter, getTranslations } from "next-intl/server";
import type { ReactNode } from "react";

import { LoadFailed, NoPermission, StatusBadge } from "@/components/list-tools";
import { StatusAction } from "@/components/status-action";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { AdminUserDetail } from "@/lib/types";

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("users");
  return { title: t("title") };
}

export default async function UserPage({ params }: { params: Promise<{ userId: string }> }) {
  const { userId } = await params;
  if (!UUID.test(userId)) notFound();
  const staff = await requireStaff(`/users/${userId}`);
  if (!staff) return <LoadFailed />;
  const t = await getTranslations();
  const format = await getFormatter();
  if (!can(staff, P.usersRead)) return <NoPermission />;

  const res = await apiGet<AdminUserDetail>(`/admin/users/${userId}`);
  if (!res.ok && res.error.status === 404) notFound();
  if (!res.ok) return <LoadFailed />;
  const { locale, memberships, active_sessions, ...user } = res.data;
  const self = user.id === staff.user.id;
  const disabled = user.status !== "active";

  const facts: [string, ReactNode][] = [
    [t("common.status"), <StatusBadge key="s" status={user.status} />],
    [t("users.emailConfirmed"), user.email_verified ? t("common.yes") : t("common.no")],
    [t("users.twoStep"), user.mfa_enrolled ? t("common.yes") : t("common.no")],
    [
      t("users.staffRoles"),
      user.platform_roles.length > 0 ? (
        <span key="r" className="font-mono" translate="no">
          {user.platform_roles.join(", ")}
        </span>
      ) : (
        t("common.none")
      ),
    ],
    [t("users.language"), locale],
    [t("users.sessions"), String(active_sessions)],
    [
      t("common.created"),
      format.dateTime(new Date(user.created_at), { dateStyle: "medium", timeStyle: "short" }),
    ],
  ];

  return (
    <div className="flex flex-col gap-6">
      <Link href="/users" className="text-primary text-sm underline-offset-4 hover:underline">
        ← {t("users.back")}
      </Link>
      <PageHeader
        title={user.display_name}
        intro={<span className="break-all">{user.email}</span>}
      />

      <Card>
        <dl className="grid gap-x-6 gap-y-3 sm:grid-cols-[max-content_1fr]">
          {facts.map(([term, value]) => (
            <div key={term} className="contents">
              <dt className="text-text-muted text-sm">{term}</dt>
              <dd className="text-sm">{value}</dd>
            </div>
          ))}
        </dl>
      </Card>

      {can(staff, P.usersManage) ? (
        <Card className="flex flex-col gap-3">
          <h2 className="text-lg font-semibold">{t("users.actions")}</h2>
          {self ? (
            <p className="text-text-muted text-sm">{t("users.yourself")}</p>
          ) : disabled ? (
            <StatusAction
              path={`/admin/users/${user.id}/status`}
              status="active"
              label={t("users.enable")}
              warning={t("users.enableConfirm", { email: user.email })}
            />
          ) : (
            <StatusAction
              path={`/admin/users/${user.id}/status`}
              status="disabled"
              label={t("users.disable")}
              warning={t("users.disableConfirm", { email: user.email })}
              danger
            />
          )}
        </Card>
      ) : null}

      <Card>
        <h2 className="mb-3 text-lg font-semibold">{t("users.memberships")}</h2>
        {memberships.length === 0 ? (
          <p className="text-text-muted text-sm">{t("users.noMemberships")}</p>
        ) : (
          <ul className="flex flex-col gap-2">
            {memberships.map((m) => (
              <li key={m.tenant_id} className="flex flex-wrap items-center gap-2">
                <span className="font-medium">{m.tenant_name}</span>
                <StatusBadge status={m.status} />
              </li>
            ))}
          </ul>
        )}
      </Card>
    </div>
  );
}
