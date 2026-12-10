import { buttonVariants } from "@dhabok/ui/button";
import { Card, PageHeader } from "@dhabok/ui/card";
import type { Metadata } from "next";
import Link from "next/link";
import { CircleAlert, CircleCheck } from "lucide-react";
import { getTranslations } from "next-intl/server";

import { LoadFailed } from "@/components/list-tools";
import { SettingsSearch } from "@/components/overview/settings-search";
import { attentionItems, countRecent } from "@/lib/attention";
import { can, P, visibleNav } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type {
  AdminTenantView,
  AdminUserView,
  ModelView,
  Page,
  PaymentProviderView,
  PlatformAlerts,
  SupportRequest,
} from "@/lib/types";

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
  const [support, alerts, payments, models] = await Promise.all([
    can(staff, P.usersRead) ? apiGet<SupportRequest[]>("/admin/support-requests") : null,
    can(staff, P.monitoringRead) ? apiGet<PlatformAlerts>("/admin/monitoring/alerts") : null,
    can(staff, P.billingRead)
      ? apiGet<PaymentProviderView[]>("/admin/billing/payment-providers")
      : null,
    can(staff, P.aiRead) ? apiGet<ModelView[]>("/admin/ai/models") : null,
  ]);
  const attention = attentionItems({
    openSupport: support?.ok ? support.data.filter((r) => r.status === "open").length : undefined,
    alertsLastDay: alerts?.ok ? countRecent(alerts.data.events) : undefined,
    payments: payments?.ok ? payments.data : undefined,
    models: models?.ok ? models.data : undefined,
  });
  const checked = [support, alerts, payments, models].some((r) => r?.ok);
  const sections = visibleNav(staff).map((i) => ({
    href: i.href,
    label: t(`nav.${i.id}`),
    keywords: t(`searchKeywords.${i.id}`),
  }));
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
        <SettingsSearch sections={sections} />
      </Card>
      {checked ? (
        <section aria-labelledby="attention-title" className="flex flex-col gap-3">
          <h2 id="attention-title" className="text-lg font-semibold">
            {t("overview.attention")}
          </h2>
          {attention.length === 0 ? (
            <p className="text-success flex items-center gap-2">
              <CircleCheck aria-hidden="true" className="size-5" />
              {t("overview.allClear")}
            </p>
          ) : (
            <ul className="flex flex-col gap-2">
              {attention.map((a) => (
                <li key={a.key}>
                  <Link
                    href={a.href}
                    prefetch={false}
                    className="rounded-ui border-border bg-surface hover:bg-surface-muted flex min-h-11 items-start gap-3 border p-3"
                  >
                    <CircleAlert
                      aria-hidden="true"
                      className="text-danger mt-0.5 size-5 shrink-0"
                    />
                    <span>{t(`overview.needs.${a.key}`, { n: a.count ?? 0 })}</span>
                  </Link>
                </li>
              ))}
            </ul>
          )}
        </section>
      ) : null}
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
