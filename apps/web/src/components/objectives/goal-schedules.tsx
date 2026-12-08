"use client";

import Link from "next/link";
import { useRouter } from "next/navigation";
import { useFormatter, useLocale, useTranslations } from "next-intl";
import { useMemo, useState, type FormEvent } from "react";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { SelectField, TextAreaField, TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import {
  browserTimeZone,
  formatTime,
  parseTime,
  timeZones,
  weekdayName,
} from "@/components/workflows/schedule-panel";
import { webFieldCodes } from "@/lib/field-codes";
import type { GoalScheduleList, GoalScheduleView } from "@/lib/types";

import { objectiveConflict } from "./objective-actions";

const FREQUENCIES = ["hourly", "daily", "weekly"] as const;
type Frequency = (typeof FREQUENCIES)[number];

const ERRORS = [
  "daily_objective_limit",
  "too_many_planning",
  "insufficient_credits",
  "module_not_enabled",
  "not_allowed",
] as const;

/** The message key for why a scheduled goal's last time was skipped. */
export function goalScheduleErrorKey(
  code: string,
): `scheduleError.${(typeof ERRORS)[number] | "other"}` {
  return `scheduleError.${ERRORS.find((c) => c === code) ?? "other"}`;
}

function bodyOf(s: GoalScheduleView, enabled: boolean) {
  return {
    goal: s.goal,
    autonomy: s.autonomy,
    budget: s.budget,
    frequency: s.frequency,
    minute: s.minute,
    hour: s.hour,
    weekday: s.weekday,
    timezone: s.timezone,
    enabled,
  };
}

/** A workspace's scheduled goals, and adding one. */
export function GoalSchedules({
  tenantId,
  workspaceId,
  list,
}: {
  tenantId: string;
  workspaceId: string;
  list: GoalScheduleList;
}) {
  const t = useTranslations("objectives");
  const tw = useTranslations("workflows");
  const locale = useLocale();
  const format = useFormatter();
  const router = useRouter();
  const action = useApiForm();
  const base = `/tenants/${tenantId}/workspaces/${workspaceId}/objective-schedules`;

  function describe(s: GoalScheduleView): string {
    const time = formatTime(s.hour, s.minute);
    if (s.frequency === "hourly") return tw("describe.hourly", { minute: s.minute });
    if (s.frequency === "daily") return tw("describe.daily", { time, tz: s.timezone });
    return tw("describe.weekly", { day: weekdayName(s.weekday, locale), time, tz: s.timezone });
  }

  async function toggle(s: GoalScheduleView) {
    const res = await action.submit(() => apiCall("PUT", `${base}/${s.id}`, bodyOf(s, !s.enabled)));
    if (res) router.refresh();
  }

  async function remove(s: GoalScheduleView) {
    if (!window.confirm(tw("removeScheduleConfirm"))) return;
    const res = await action.submit(() => apiCall("DELETE", `${base}/${s.id}`));
    if (res) router.refresh();
  }

  if (list.schedules.length === 0 && !list.can_add) return null;

  return (
    <details className="group">
      <summary className="text-primary cursor-pointer font-medium">
        {t("goalSchedules")} ({list.schedules.length})
      </summary>
      <div className="mt-3 flex flex-col gap-4">
        <p className="text-text-muted max-w-prose text-sm">{t("goalSchedulesIntro")}</p>
        <FormAlert message={action.message} error={action.error} />
        {list.schedules.length === 0 ? (
          <p className="text-text-muted text-sm">{t("noGoalSchedules")}</p>
        ) : (
          <ul className="flex flex-col gap-3">
            {list.schedules.map((s) => (
              <li key={s.id} className="border-border flex flex-col gap-2 rounded-md border p-3">
                <p className="font-medium break-words">{describe(s)}</p>
                <p className="text-sm break-words whitespace-pre-wrap">{s.goal}</p>
                <p className="text-text-muted text-sm">
                  {t(`autonomy${s.autonomy === 1 ? "1" : s.autonomy === 3 ? "3" : "2"}`)}
                  {s.budget !== null
                    ? ` · ${t("scheduleBudget", { budget: format.number(s.budget) })}`
                    : ""}
                </p>
                <p className="text-sm">
                  {s.enabled && s.next_run_at
                    ? tw("nextRun", {
                        date: format.dateTime(new Date(s.next_run_at), {
                          dateStyle: "medium",
                          timeStyle: "short",
                        }),
                      })
                    : tw("off")}
                  {s.last_objective_status ? (
                    <>
                      {` · ${t("lastGoal", { status: t(`status.${s.last_objective_status}`) })} `}
                      <Link
                        href={`/orgs/${tenantId}/objectives/${workspaceId}/${s.last_objective_id}`}
                        className="text-primary underline-offset-4 hover:underline"
                      >
                        {t("openLastGoal")}
                      </Link>
                    </>
                  ) : null}
                </p>
                {s.last_error ? (
                  <p className="text-danger text-sm">{t(goalScheduleErrorKey(s.last_error))}</p>
                ) : null}
                <p className="text-text-muted text-sm">
                  {t("startsAs", { name: s.run_as_name ?? t("formerMember") })}
                </p>
                {s.can_change ? (
                  <div className="flex flex-wrap gap-2">
                    <Button
                      variant="outline"
                      size="sm"
                      onClick={() => toggle(s)}
                      disabled={action.pending}
                    >
                      {s.enabled ? tw("turnOff") : tw("turnOn")}
                    </Button>
                    <Button
                      variant="outline"
                      size="sm"
                      onClick={() => remove(s)}
                      disabled={action.pending}
                    >
                      {tw("removeSchedule")}
                    </Button>
                  </div>
                ) : null}
              </li>
            ))}
          </ul>
        )}
        {list.can_add ? (
          <div className="flex flex-col gap-2">
            <p className="text-text-muted text-sm">
              {tw("scheduleLimit", { max: list.max_per_org })}
            </p>
            <AddGoalSchedule base={base} workspaceId={workspaceId} />
          </div>
        ) : null}
      </div>
    </details>
  );
}

function AddGoalSchedule({ base, workspaceId }: { base: string; workspaceId: string }) {
  const t = useTranslations("objectives");
  const tw = useTranslations("workflows");
  const locale = useLocale();
  const router = useRouter();
  const form = useApiForm({ fieldCodes: webFieldCodes });
  const [goal, setGoal] = useState("");
  const [autonomy, setAutonomy] = useState("2");
  const [budget, setBudget] = useState("");
  const [frequency, setFrequency] = useState<Frequency>("weekly");
  const [time, setTime] = useState("09:00");
  const [minute, setMinute] = useState("0");
  const [weekday, setWeekday] = useState("1");
  const [timezone, setTimezone] = useState(browserTimeZone);
  const zones = useMemo(() => timeZones(timezone), [timezone]);
  const p = `goal-schedule-${workspaceId}`;

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const at = parseTime(time) ?? { hour: -1, minute: -1 };
    const res = await form.submit(() =>
      apiCall("POST", base, {
        goal,
        autonomy: Number(autonomy),
        budget: budget.trim() === "" ? null : Number(budget),
        frequency,
        minute: frequency === "hourly" ? Number(minute) : at.minute,
        hour: frequency === "hourly" ? 0 : at.hour,
        weekday: Number(weekday),
        timezone,
        enabled: true,
      }),
    );
    if (res) {
      setGoal("");
      router.refresh();
    }
  }

  const conflict = form.error?.code === "conflict" ? objectiveConflict(form.error.details) : null;
  const message = conflict ? t(`conflict.${conflict}`) : form.message;

  return (
    <form onSubmit={onSubmit} noValidate className="flex max-w-xl flex-col gap-4">
      <FormAlert message={message} error={form.error} />
      <TextAreaField
        id={`${p}-goal`}
        label={t("goal")}
        rows={3}
        maxLength={20_000}
        required
        value={goal}
        onChange={(e) => setGoal(e.target.value)}
        error={form.fieldError("goal")}
      />
      <div className="grid gap-4 sm:grid-cols-2">
        <SelectField
          id={`${p}-autonomy`}
          label={t("autonomy")}
          value={autonomy}
          onChange={(e) => setAutonomy(e.target.value)}
          error={form.fieldError("autonomy")}
        >
          <option value="2">{t("autonomy2")}</option>
          <option value="1">{t("autonomy1")}</option>
          <option value="3">{t("autonomy3")}</option>
        </SelectField>
        <TextField
          id={`${p}-budget`}
          type="number"
          inputMode="decimal"
          min={0}
          label={t("budget")}
          value={budget}
          onChange={(e) => setBudget(e.target.value)}
          error={form.fieldError("budget")}
        />
      </div>
      <SelectField
        id={`${p}-frequency`}
        label={tw("frequency")}
        value={frequency}
        onChange={(e) => setFrequency(e.target.value as Frequency)}
        error={form.fieldError("frequency")}
      >
        {FREQUENCIES.map((f) => (
          <option key={f} value={f}>
            {tw(`every.${f}`)}
          </option>
        ))}
      </SelectField>
      {frequency === "weekly" ? (
        <SelectField
          id={`${p}-weekday`}
          label={tw("weekday")}
          value={weekday}
          onChange={(e) => setWeekday(e.target.value)}
          error={form.fieldError("weekday")}
        >
          {[1, 2, 3, 4, 5, 6, 7].map((d) => (
            <option key={d} value={d}>
              {weekdayName(d, locale)}
            </option>
          ))}
        </SelectField>
      ) : null}
      {frequency === "hourly" ? (
        <TextField
          id={`${p}-minute`}
          label={tw("minute")}
          hint={tw("minuteHint")}
          inputMode="numeric"
          value={minute}
          onChange={(e) => setMinute(e.target.value)}
          error={form.fieldError("minute")}
        />
      ) : (
        <TextField
          id={`${p}-time`}
          type="time"
          label={tw("time")}
          value={time}
          onChange={(e) => setTime(e.target.value)}
          error={form.fieldError("hour") ?? form.fieldError("minute")}
        />
      )}
      {frequency !== "hourly" ? (
        <SelectField
          id={`${p}-timezone`}
          label={tw("timezone")}
          value={timezone}
          onChange={(e) => setTimezone(e.target.value)}
          error={form.fieldError("timezone")}
        >
          {zones.map((z) => (
            <option key={z} value={z}>
              {z}
            </option>
          ))}
        </SelectField>
      ) : null}
      <div>
        <Button type="submit" disabled={form.pending || goal.trim() === ""}>
          {tw("saveSchedule")}
        </Button>
      </div>
    </form>
  );
}
