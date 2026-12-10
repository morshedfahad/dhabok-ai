import { getFormatter, getTranslations } from "next-intl/server";

import { Card } from "@dhabok/ui/card";
import type { GrowthFunnel as Funnel } from "@/lib/types";

export const STEPS = [
  "signed_up",
  "verified",
  "in_organization",
  "has_team",
  "first_goal",
  "first_result",
  "came_back",
] as const;

/** Each step's count and its share of sign-ups (0 when nobody signed up). */
export function funnelRows(f: Funnel) {
  return STEPS.map((key) => ({
    key,
    count: f[key],
    share: f.signed_up > 0 ? f[key] / f.signed_up : 0,
  }));
}

/** From sign-up to first result, as bars. */
export async function GrowthFunnel({ funnel }: { funnel: Funnel }) {
  const t = await getTranslations("growth");
  const format = await getFormatter();
  const minutes = funnel.median_minutes_to_first_result;
  return (
    <Card className="flex flex-col gap-4">
      <div className="flex flex-col gap-1">
        <h2 className="text-lg font-semibold">{t("title")}</h2>
        <p className="text-text-muted text-sm">{t("intro", { days: funnel.days })}</p>
      </div>
      <table className="w-full text-left text-sm">
        <thead className="sr-only">
          <tr>
            <th scope="col">{t("step")}</th>
            <th scope="col">{t("people")}</th>
            <th scope="col">{t("share")}</th>
          </tr>
        </thead>
        <tbody>
          {funnelRows(funnel).map((r) => (
            <tr key={r.key}>
              <th scope="row" className="py-1.5 pe-3 font-medium whitespace-nowrap">
                {t(`steps.${r.key}`)}
              </th>
              <td className="w-full py-1.5">
                <div
                  className="bg-surface-muted h-3 overflow-hidden rounded-full"
                  aria-hidden="true"
                >
                  <div className="bg-primary h-full" style={{ width: `${r.share * 100}%` }} />
                </div>
              </td>
              <td className="py-1.5 ps-3 text-end whitespace-nowrap tabular-nums">
                {format.number(r.count)}{" "}
                <span className="text-text-muted">
                  ({format.number(r.share, { style: "percent", maximumFractionDigits: 0 })})
                </span>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      <p className="text-sm">
        {minutes === null || minutes === undefined
          ? t("noResultYet")
          : t("median", { minutes: format.number(minutes) })}
      </p>
    </Card>
  );
}
