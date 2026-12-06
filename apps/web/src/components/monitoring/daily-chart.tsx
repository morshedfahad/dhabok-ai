import { useFormatter, useTranslations } from "next-intl";

import type { DayUsage } from "@/lib/types";

/** Runs per day as bars (failed runs in red), with the same numbers as a table for screen readers. */
export function DailyChart({ days }: { days: DayUsage[] }) {
  const t = useTranslations("monitoring");
  const format = useFormatter();
  const most = Math.max(1, ...days.map((d) => d.runs));
  const label = (day: string) =>
    format.dateTime(new Date(`${day}T00:00:00Z`), {
      month: "short",
      day: "numeric",
      timeZone: "UTC",
    });
  return (
    <div className="flex flex-col gap-3">
      <div aria-hidden="true" className="flex h-40 items-end gap-1">
        {days.map((d) => (
          <div
            key={d.day}
            title={`${label(d.day)}: ${t("chartTip", { runs: d.runs, failed: d.failed_runs })}`}
            className="bg-surface-muted relative flex h-full min-w-1 flex-1 flex-col justify-end overflow-hidden rounded-sm"
          >
            <div
              className="bg-primary flex flex-col justify-end"
              style={{ height: `${(d.runs / most) * 100}%` }}
            >
              <div
                className="bg-danger"
                style={{ height: d.runs ? `${(d.failed_runs / d.runs) * 100}%` : 0 }}
              />
            </div>
          </div>
        ))}
      </div>
      <div aria-hidden="true" className="text-text-muted flex justify-between text-xs">
        <span>{days[0] ? label(days[0].day) : ""}</span>
        <span>{days.at(-1) ? label(days.at(-1)?.day ?? "") : ""}</span>
      </div>
      <p aria-hidden="true" className="text-text-muted flex gap-4 text-xs">
        <span className="flex items-center gap-1">
          <span className="bg-primary inline-block size-3 rounded-sm" /> {t("legendRuns")}
        </span>
        <span className="flex items-center gap-1">
          <span className="bg-danger inline-block size-3 rounded-sm" /> {t("legendFailed")}
        </span>
      </p>
      <table className="sr-only">
        <caption>{t("daily")}</caption>
        <thead>
          <tr>
            <th scope="col">{t("day")}</th>
            <th scope="col">{t("runs")}</th>
            <th scope="col">{t("failed")}</th>
            <th scope="col">{t("creditsUsed")}</th>
          </tr>
        </thead>
        <tbody>
          {days.map((d) => (
            <tr key={d.day}>
              <th scope="row">{label(d.day)}</th>
              <td>{d.runs}</td>
              <td>{d.failed_runs}</td>
              <td>{format.number(Number(d.credits_used), { maximumFractionDigits: 4 })}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
