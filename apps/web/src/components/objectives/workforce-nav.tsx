import Link from "next/link";
import { getTranslations } from "next-intl/server";

/** Links between the AI Workforce pages: goals and departments. */
export async function WorkforceNav({
  tenantId,
  current,
}: {
  tenantId: string;
  current: "goals" | "departments" | "artifacts";
}) {
  const t = await getTranslations("departments");
  const items = [
    { key: "goals", href: `/orgs/${tenantId}/objectives`, label: t("navGoals") },
    { key: "departments", href: `/orgs/${tenantId}/departments`, label: t("navDepartments") },
    { key: "artifacts", href: `/orgs/${tenantId}/artifacts`, label: t("navArtifacts") },
  ] as const;
  return (
    <nav aria-label={t("navLabel")} className="flex flex-wrap gap-2">
      {items.map((i) => (
        <Link
          key={i.key}
          href={i.href}
          aria-current={i.key === current ? "page" : undefined}
          className={`rounded-ui border px-3 py-1.5 text-sm font-medium ${
            i.key === current
              ? "border-primary bg-primary text-primary-foreground"
              : "border-border hover:bg-surface-muted"
          }`}
        >
          {i.label}
        </Link>
      ))}
    </nav>
  );
}
