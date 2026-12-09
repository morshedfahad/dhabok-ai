"use client";

import Link from "next/link";
import { useLocale, useTranslations } from "next-intl";
import { useMemo, useState } from "react";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { SelectField, TextAreaField } from "@dhabok/ui/field";
import { pickText } from "@dhabok/ui/localized";
import { rank } from "@/lib/suggest";
import type { DepartmentTemplateChoice } from "@/lib/types";

export interface SetupWorkspace {
  id: string;
  name: string;
  canBuildTeam: boolean;
  /** Lowercased names of departments it already has. */
  existing: string[];
}

type Result = { name: string; outcome: "built" | "exists" | "failed" };

/**
 * Onboarding: describe the business, get department suggestions from the
 * templates, and build the chosen ones with their teams in one go.
 */
export function WorkforceSetup({
  tenantId,
  workspaces,
  templates,
}: {
  tenantId: string;
  workspaces: SetupWorkspace[];
  templates: DepartmentTemplateChoice[];
}) {
  const t = useTranslations("workforceSetup");
  const locale = useLocale();
  const [workspaceId, setWorkspaceId] = useState(workspaces[0]?.id ?? "");
  const [about, setAbout] = useState("");
  const [picked, setPicked] = useState<Set<string> | null>(null);
  const [busy, setBusy] = useState(false);
  const [results, setResults] = useState<Result[] | null>(null);
  const ws = workspaces.find((w) => w.id === workspaceId);

  const { ranked, matched } = useMemo(
    () =>
      rank(about, templates, (x) =>
        [
          ...Object.values(x.name),
          ...Object.values(x.description),
          ...x.roles.map((r) => `${r.name} ${r.role} ${r.goal}`),
        ].join(" "),
      ),
    [about, templates],
  );
  const chosen = picked ?? matched;

  function toggle(id: string) {
    const next = new Set(chosen);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    setPicked(next);
  }

  async function build() {
    if (!ws) return;
    setBusy(true);
    const out: Result[] = [];
    for (const x of ranked.filter((x) => chosen.has(x.id))) {
      const name = pickText(x.name, locale);
      if (ws.existing.includes(name.toLowerCase())) {
        out.push({ name, outcome: "exists" });
        continue;
      }
      const res = await apiCall("POST", `/tenants/${tenantId}/workspaces/${ws.id}/departments`, {
        name,
        description: pickText(x.description, locale),
        responsibilities: "",
        template_id: x.id,
        build_team: ws.canBuildTeam,
      });
      out.push({
        name,
        outcome: res.ok ? "built" : res.error.code === "conflict" ? "exists" : "failed",
      });
    }
    setResults(out);
    setBusy(false);
  }

  if (results) {
    return (
      <div className="flex flex-col gap-4">
        <Alert tone={results.some((r) => r.outcome === "failed") ? "danger" : "success"}>
          {t("done")}
        </Alert>
        <ul className="flex flex-col gap-1 text-sm">
          {results.map((r) => (
            <li key={r.name}>
              {r.name}: {t(`outcome.${r.outcome}`)}
            </li>
          ))}
        </ul>
        <div className="flex flex-wrap gap-3">
          <Link
            href={`/orgs/${tenantId}/departments`}
            className="text-primary underline-offset-4 hover:underline"
          >
            {t("seeDepartments")}
          </Link>
          <Link
            href={`/orgs/${tenantId}/objectives`}
            className="text-primary underline-offset-4 hover:underline"
          >
            {t("giveGoal")}
          </Link>
        </div>
      </div>
    );
  }

  return (
    <div className="flex flex-col gap-6">
      <ol className="flex flex-col gap-6">
        <li className="flex flex-col gap-3">
          <h2 className="text-lg font-semibold">{t("step1")}</h2>
          {workspaces.length > 1 ? (
            <SelectField
              id="setup-workspace"
              label={t("workspace")}
              value={workspaceId}
              onChange={(e) => setWorkspaceId(e.target.value)}
            >
              {workspaces.map((w) => (
                <option key={w.id} value={w.id}>
                  {w.name}
                </option>
              ))}
            </SelectField>
          ) : null}
          <TextAreaField
            id="setup-about"
            label={t("about")}
            hint={t("aboutHint")}
            rows={4}
            maxLength={4000}
            value={about}
            onChange={(e) => {
              setAbout(e.target.value);
              setPicked(null);
            }}
          />
        </li>
        <li className="flex flex-col gap-3">
          <h2 className="text-lg font-semibold">{t("step2")}</h2>
          <p className="text-text-muted text-sm">
            {about.trim() ? t("suggested", { n: matched.size }) : t("pickHint")}
          </p>
          <fieldset className="flex flex-col gap-2">
            <legend className="sr-only">{t("step2")}</legend>
            {ranked.map((x) => {
              const name = pickText(x.name, locale);
              const has = ws?.existing.includes(name.toLowerCase()) ?? false;
              return (
                <label
                  key={x.id}
                  className="border-border flex items-start gap-3 rounded-md border p-3"
                >
                  <input
                    type="checkbox"
                    className="mt-1 size-4"
                    checked={chosen.has(x.id)}
                    onChange={() => toggle(x.id)}
                  />
                  <span className="flex flex-col gap-0.5">
                    <span className="font-medium">
                      {name}
                      {matched.has(x.id) ? (
                        <span className="text-primary text-xs font-normal">
                          {" "}
                          · {t("suggestedTag")}
                        </span>
                      ) : null}
                      {has ? (
                        <span className="text-text-muted text-xs font-normal">
                          {" "}
                          · {t("alreadyThere")}
                        </span>
                      ) : null}
                    </span>
                    <span className="text-text-muted text-sm">
                      {pickText(x.description, locale)}
                    </span>
                    <span className="text-text-muted text-xs">
                      {t("team", { roles: x.roles.map((r) => r.name).join(", ") })}
                    </span>
                  </span>
                </label>
              );
            })}
          </fieldset>
        </li>
        <li className="flex flex-col gap-3">
          <h2 className="text-lg font-semibold">{t("step3")}</h2>
          {ws && !ws.canBuildTeam ? (
            <p className="text-text-muted text-sm">{t("noTeams")}</p>
          ) : null}
          <div>
            <Button onClick={build} disabled={busy || chosen.size === 0 || !ws}>
              {busy ? t("building") : t("build", { n: chosen.size })}
            </Button>
          </div>
        </li>
      </ol>
    </div>
  );
}
