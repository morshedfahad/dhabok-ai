import { buttonVariants } from "@dhabok/ui/button";
import { Card, PageHeader } from "@dhabok/ui/card";
import type { Metadata } from "next";
import Link from "next/link";
import { getTranslations } from "next-intl/server";

import { LoadFailed } from "@/components/list-tools";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { AdminTenantView, AdminUserView, Page } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("overview");
  return { title: t("title") };
}

export default async function OverviewPage() {
  const staff = await requireStaff("/");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations();
  const [users, tenants] = await Promise.all([
    can(staff, P.usersRead) ? apiGet<Page<AdminUserView>>("/admin/users?limit=1") : null,
    can(staff, P.tenantsRead) ? apiGet<Page<AdminTenantView>>("/admin/tenants?limit=1") : null,
  ]);
  const cards = [
    { title: t("nav.users"), href: "/users", res: users },
    { title: t("nav.organizations"), href: "/organizations", res: tenants },
  ].filter((c) => c.res !== null);

  return (
    <div className="flex flex-col gap-6">
      <PageHeader
        title={t("overview.title")}
        intro={t("overview.signedInAs", { name: staff.user.display_name })}
      />
      <Card>
        <h2 className="mb-2 text-sm font-medium">{t("overview.yourRoles")}</h2>
        <ul className="flex flex-wrap gap-2">
          {staff.roles.map((r) => (
            <li
              key={r}
              translate="no"
              className="rounded-ui bg-surface-muted px-2 py-1 font-mono text-sm"
            >
              {r}
            </li>
          ))}
        </ul>
      </Card>
      <div className="grid gap-4 sm:grid-cols-2">
        {cards.map((c) => (
          <Card key={c.href} className="flex flex-col gap-3">
            <h2 className="text-lg font-semibold">{c.title}</h2>
            <p className="text-text-muted">
              {c.res?.ok
                ? t("overview.total", { count: c.res.data.total })
                : t("common.loadFailed")}
            </p>
            <div>
              <Link href={c.href} className={buttonVariants({ variant: "outline", size: "sm" })}>
                {t("overview.open")}
              </Link>
            </div>
          </Card>
        ))}
      </div>
    </div>
  );
}
