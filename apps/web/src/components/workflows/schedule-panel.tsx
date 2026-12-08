"use client";

import { useRouter } from "next/navigation";
import { useFormatter, useLocale, useTranslations } from "next-intl";
import { useMemo, useState, type FormEvent } from "react";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { SelectField, TextAreaField, TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { webFieldCodes } from "@/lib/field-codes";
import type { ScheduleList, ScheduleView } from "@/lib/types";

import { workflowConflict } from "./workflow-form";

const FREQUENCIES = ["hourly", "daily", "weekly"] as const;
type Frequency = (typeof FREQUENCIES)[number];

const SCHEDULE_ERRORS = [
  "too_many_active_runs",
  "daily_run_limit",
  "insufficient_credits",
  "module_not_enabled",
  "not_allowed",
] as const;

/** The message key for why a schedule's last time didn't start a run. */
export function scheduleErrorKey(
  code: string,
): `scheduleError.${(typeof SCHEDULE_ERRORS)[number] | "other"}` {
  return `scheduleError.${SCHEDULE_ERRORS.find((c) => c === code) ?? "other"}`;
}

/** "09:30" → hour and minute; null when it isn't a time. */
export function parseTime(value: string): { hour: number; minute: number } | null {
  const m = /^(\d{1,2}):(\d{2})$/.exec(value.trim());
  if (!m) return null;
  const hour = Number(m[1]);
  const minute = Number(m[2]);
  return hour <= 23 && minute <= 59 ? { hour, minute } : null;
}

/** Hour and minute as "09:30". */
export function formatTime(hour: number, minute: number): string {
  return `${String(hour).padStart(2, "0")}:${String(minute).padStart(2, "0")}`;
}

/** The name of ISO weekday `day` (1 Monday … 7 Sunday) in `locale`. */
export function weekdayName(day: number, locale: string): string {
  // 5 January 2026 is a Monday.
  const date = new Date(Date.UTC(2026, 0, 4 + day));
  return new Intl.DateTimeFormat(locale, { weekday: "long", timeZone: "UTC" }).format(date);
}

export function browserTimeZone(): string {
  try {
    return Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
  } catch {
    return "UTC";
  }
}

export function timeZones(current: string): string[] {
  let all: string[] = [];
  try {
    all =
      (Intl as { supportedValuesOf?: (k: string) => string[] }).supportedValuesOf?.("timeZone") ??
      [];
  } catch {
    all = [];
  }
  const set = new Set(["UTC", ...all, current]);
  return [...set].sort();
}

function bodyOf(s: ScheduleView, enabled: boolean) {
  return {
    input: s.input,
    frequency: s.frequency,
    minute: s.minute,
    hour: s.hour,
    weekday: s.weekday,
    timezone: s.timezone,
    enabled,
  };
}

/** A workflow's schedules: what they are, when they run next, and (for managers) changes. */
export function SchedulePanel({
  tenantId,
  workspaceId,
  workflowId,
  list,
}: {
  tenantId: string;
  workspaceId: string;
  workflowId: string;
  list: ScheduleList;
}) {
  const t = useTranslations("workflows");
  const locale = useLocale();
  const format = useFormatter();
  const router = useRouter();
  const action = useApiForm();
  const base = `/tenants/${tenantId}/workspaces/${workspaceId}`;

  function describe(s: ScheduleView): string {
    const time = formatTime(s.hour, s.minute);
    if (s.frequency === "hourly") return t("describe.hourly", { minute: s.minute });
    if (s.frequency === "daily") return t("describe.daily", { time, tz: s.timezone });
    return t("describe.weekly", { day: weekdayName(s.weekday, locale), time, tz: s.timezone });
  }

  async function toggle(s: ScheduleView) {
    const res = await action.submit(() =>
      apiCall("PUT", `${base}/workflow-schedules/${s.id}`, bodyOf(s, !s.enabled)),
    );
    if (res) router.refresh();
  }

  async function remove(s: ScheduleView) {
    if (!window.confirm(t("removeScheduleConfirm"))) return;
    const res = await action.submit(() => apiCall("DELETE", `${base}/workflow-schedules/${s.id}`));
    if (res) router.refresh();
  }

  return (
    <div className="flex flex-col gap-4">
      <p className="text-text-muted max-w-prose text-sm">{t("schedulesIntro")}</p>
      <FormAlert message={action.message} error={action.error} />
      {list.schedules.length === 0 ? (
        <p className="text-text-muted">{t("noSchedules")}</p>
      ) : (
        <ul className="flex flex-col gap-3" data-testid="schedule-list">
          {list.schedules.map((s) => (
            <li key={s.id} className="border-border flex flex-col gap-2 rounded-md border p-3">
              <p className="font-medium break-words">{describe(s)}</p>
              <p className="text-sm">
                {s.enabled && s.next_run_at
                  ? t("nextRun", {
                      date: format.dateTime(new Date(s.next_run_at), {
                        dateStyle: "medium",
                        timeStyle: "short",
                      }),
                    })
                  : t("off")}
                {s.last_run_status
                  ? ` · ${t("lastRun", { status: t(`status.${s.last_run_status}`) })}`
                  : ""}
              </p>
              {s.last_error ? (
                <p className="text-danger text-sm">{t(scheduleErrorKey(s.last_error))}</p>
              ) : null}
              {s.input ? (
                <p className="text-text-muted text-sm break-words whitespace-pre-wrap">{s.input}</p>
              ) : null}
              <p className="text-text-muted text-sm">
                {t("runsAs", { name: s.run_as_name ?? t("formerMember") })}
              </p>
              {list.can_manage ? (
                <div className="flex flex-wrap gap-2">
                  <Button
                    variant="outline"
                    size="sm"
                    onClick={() => toggle(s)}
                    disabled={action.pending}
                  >
                    {s.enabled ? t("turnOff") : t("turnOn")}
                  </Button>
                  <Button
                    variant="outline"
                    size="sm"
                    onClick={() => remove(s)}
                    disabled={action.pending}
                  >
                    {t("removeSchedule")}
                  </Button>
                </div>
              ) : null}
            </li>
          ))}
        </ul>
      )}
      {list.can_manage ? (
        <details>
          <summary className="text-primary w-fit cursor-pointer font-medium underline-offset-4 hover:underline">
            {t("addSchedule")}
          </summary>
          <div className="mt-4">
            <p className="text-text-muted mb-3 text-sm">
              {t("scheduleLimit", { max: list.max_schedules_per_org })}
            </p>
            <AddSchedule base={base} workflowId={workflowId} />
          </div>
        </details>
      ) : null}
    </div>
  );
}

function AddSchedule({ base, workflowId }: { base: string; workflowId: string }) {
  const t = useTranslations("workflows");
  const locale = useLocale();
  const router = useRouter();
  const form = useApiForm({ fieldCodes: webFieldCodes });
  const [frequency, setFrequency] = useState<Frequency>("daily");
  const [time, setTime] = useState("09:00");
  const [minute, setMinute] = useState("0");
  const [weekday, setWeekday] = useState("1");
  const [timezone, setTimezone] = useState(browserTimeZone);
  const [input, setInput] = useState("");
  const zones = useMemo(() => timeZones(timezone), [timezone]);

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const at = parseTime(time) ?? { hour: -1, minute: -1 };
    const res = await form.submit(() =>
      apiCall("POST", `${base}/workflows/${workflowId}/schedules`, {
        input,
        frequency,
        // Not a number: sent as is, so the server names the field.
        minute: frequency === "hourly" ? Number(minute) : at.minute,
        hour: frequency === "hourly" ? 0 : at.hour,
        weekday: Number(weekday),
        timezone,
        enabled: true,
      }),
    );
    if (res) {
      setInput("");
      router.refresh();
    }
  }

  const conflict = form.error?.code === "conflict" ? workflowConflict(form.error.details) : null;
  const message = conflict ? t(`conflict.${conflict}`) : form.message;

  return (
    <form onSubmit={onSubmit} noValidate className="flex max-w-xl flex-col gap-4">
      <FormAlert message={message} error={form.error} />
      <SelectField
        id="frequency"
        label={t("frequency")}
        value={frequency}
        onChange={(e) => setFrequency(e.target.value as Frequency)}
        error={form.fieldError("frequency")}
      >
        {FREQUENCIES.map((f) => (
          <option key={f} value={f}>
            {t(`every.${f}`)}
          </option>
        ))}
      </SelectField>
      {frequency === "weekly" ? (
        <SelectField
          id="weekday"
          label={t("weekday")}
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
          id="minute"
          label={t("minute")}
          hint={t("minuteHint")}
          inputMode="numeric"
          value={minute}
          onChange={(e) => setMinute(e.target.value)}
          error={form.fieldError("minute")}
        />
      ) : (
        <TextField
          id="time"
          type="time"
          label={t("time")}
          value={time}
          onChange={(e) => setTime(e.target.value)}
          error={form.fieldError("hour") ?? form.fieldError("minute")}
        />
      )}
      {frequency !== "hourly" ? (
        <SelectField
          id="timezone"
          label={t("timezone")}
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
      <TextAreaField
        id="schedule-input"
        label={t("scheduleInput")}
        hint={t("inputHint")}
        rows={3}
        maxLength={20_000}
        value={input}
        onChange={(e) => setInput(e.target.value)}
        error={form.fieldError("input")}
      />
      <div>
        <Button type="submit" disabled={form.pending}>
          {t("saveSchedule")}
        </Button>
      </div>
    </form>
  );
}
