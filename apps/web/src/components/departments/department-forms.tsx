"use client";

import { useRouter } from "next/navigation";
import { useLocale, useTranslations } from "next-intl";
import { useState, type FormEvent } from "react";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { SelectField, TextAreaField, TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { pickText } from "@dhabok/ui/localized";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { webFieldCodes } from "@/lib/field-codes";
import type { DepartmentTemplateChoice, DepartmentView } from "@/lib/types";

const CONFLICTS = ["department_exists", "department_limit"] as const;

/** Which department conflict the API reported, if one this app explains. */
export function departmentConflict(
  details: Record<string, unknown> | undefined,
): (typeof CONFLICTS)[number] | null {
  const reason = details?.reason;
  return CONFLICTS.find((c) => c === reason) ?? null;
}

/** Add a department: blank or from a template, optionally with its team. */
export function NewDepartment({
  tenantId,
  workspaceId,
  templates,
  canBuildTeam,
}: {
  tenantId: string;
  workspaceId: string;
  templates: DepartmentTemplateChoice[];
  canBuildTeam: boolean;
}) {
  const t = useTranslations("departments");
  const locale = useLocale();
  const router = useRouter();
  const form = useApiForm({ fieldCodes: webFieldCodes });
  const [templateId, setTemplateId] = useState("");
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [responsibilities, setResponsibilities] = useState("");
  const [team, setTeam] = useState(true);
  const p = `dept-new-${workspaceId}`;
  const template = templates.find((x) => x.id === templateId);

  function choose(id: string) {
    const next = templates.find((x) => x.id === id);
    const before = templates.find((x) => x.id === templateId);
    if (next && (name.trim() === "" || (before && name === pickText(before.name, locale)))) {
      setName(pickText(next.name, locale));
    }
    setTemplateId(id);
  }

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const res = await form.submit(() =>
      apiCall<DepartmentView>(
        "POST",
        `/tenants/${tenantId}/workspaces/${workspaceId}/departments`,
        {
          name,
          description,
          responsibilities,
          template_id: templateId || null,
          build_team: Boolean(template) && canBuildTeam && team,
        },
      ),
    );
    if (res) {
      setName("");
      setDescription("");
      setResponsibilities("");
      setTemplateId("");
      router.refresh();
    }
  }

  const conflict = form.error?.code === "conflict" ? departmentConflict(form.error.details) : null;
  const message = conflict ? t(`conflict.${conflict}`) : form.message;

  return (
    <form onSubmit={onSubmit} noValidate className="flex max-w-xl flex-col gap-4">
      <FormAlert message={message} error={form.error} />
      <SelectField
        id={`${p}-template`}
        label={t("template")}
        hint={t("templateHint")}
        value={templateId}
        onChange={(e) => choose(e.target.value)}
        error={form.fieldError("template_id")}
      >
        <option value="">{t("blank")}</option>
        {templates.map((x) => (
          <option key={x.id} value={x.id}>
            {pickText(x.name, locale)}
          </option>
        ))}
      </SelectField>
      {template ? (
        <p className="text-text-muted text-sm">{pickText(template.description, locale)}</p>
      ) : null}
      <TextField
        id={`${p}-name`}
        label={t("name")}
        maxLength={80}
        required
        value={name}
        onChange={(e) => setName(e.target.value)}
        error={form.fieldError("name")}
      />
      <TextAreaField
        id={`${p}-description`}
        label={t("description")}
        hint={template ? t("descriptionFromTemplate") : undefined}
        rows={2}
        maxLength={1000}
        value={description}
        onChange={(e) => setDescription(e.target.value)}
        error={form.fieldError("description")}
      />
      <TextAreaField
        id={`${p}-responsibilities`}
        label={t("responsibilities")}
        hint={t("responsibilitiesHint")}
        rows={3}
        maxLength={4000}
        value={responsibilities}
        onChange={(e) => setResponsibilities(e.target.value)}
        error={form.fieldError("responsibilities")}
      />
      {template && template.roles.length > 0 ? (
        canBuildTeam ? (
          <label className="flex items-start gap-3">
            <input
              type="checkbox"
              checked={team}
              onChange={(e) => setTeam(e.target.checked)}
              className="mt-1 size-4 accent-[var(--color-primary)]"
            />
            <span>
              <span className="font-medium">{t("buildTeam")}</span>
              <span className="text-text-muted block text-sm">
                {t("buildTeamHint", { roles: template.roles.map((r) => r.name).join(", ") })}
              </span>
            </span>
          </label>
        ) : (
          <p className="text-text-muted text-sm">{t("buildTeamNotAllowed")}</p>
        )
      ) : null}
      <div>
        <Button type="submit" disabled={form.pending || name.trim() === ""}>
          {t("create")}
        </Button>
      </div>
    </form>
  );
}

interface Row {
  agent_id: string;
  title: string;
  reports_to: string;
}

/** Change a department's details, status and members (the org chart). */
export function EditDepartment({
  tenantId,
  workspaceId,
  department,
  agents,
}: {
  tenantId: string;
  workspaceId: string;
  department: DepartmentView;
  agents: { id: string; name: string }[];
}) {
  const t = useTranslations("departments");
  const router = useRouter();
  const details = useApiForm({ fieldCodes: webFieldCodes });
  const team = useApiForm({ fieldCodes: webFieldCodes });
  const [saved, setSaved] = useState<"details" | "members" | null>(null);
  const [rows, setRows] = useState<Row[]>(
    department.members.map((m) => ({
      agent_id: m.agent_id,
      title: m.title,
      reports_to: m.reports_to ?? "",
    })),
  );
  const [adding, setAdding] = useState("");
  const base = `/tenants/${tenantId}/workspaces/${workspaceId}/departments/${department.id}`;
  const p = `dept-${department.id}`;
  const nameOf = new Map(agents.map((a) => [a.id, a.name]));
  for (const m of department.members) nameOf.set(m.agent_id, m.agent_name);
  const outside = agents.filter((a) => !rows.some((r) => r.agent_id === a.id));

  async function saveDetails(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(null);
    const data = new FormData(event.currentTarget);
    const res = await details.submit(() =>
      apiCall("PUT", base, {
        name: String(data.get(`${p}-name`) ?? ""),
        description: String(data.get(`${p}-description`) ?? ""),
        responsibilities: String(data.get(`${p}-responsibilities`) ?? ""),
        status: String(data.get(`${p}-status`) ?? "active"),
      }),
    );
    if (res) {
      setSaved("details");
      router.refresh();
    }
  }

  async function saveMembers() {
    setSaved(null);
    const res = await team.submit(() =>
      apiCall("PUT", `${base}/members`, {
        members: rows.map((r) => ({
          agent_id: r.agent_id,
          title: r.title,
          reports_to: r.reports_to || null,
        })),
      }),
    );
    if (res) {
      setSaved("members");
      router.refresh();
    }
  }

  function change(i: number, patch: Partial<Row>) {
    setRows((rs) => rs.map((r, j) => (j === i ? { ...r, ...patch } : r)));
  }

  function remove(i: number) {
    const gone = rows[i]?.agent_id;
    setRows((rs) =>
      rs
        .filter((_, j) => j !== i)
        .map((r) => (r.reports_to === gone ? { ...r, reports_to: "" } : r)),
    );
  }

  const conflict =
    details.error?.code === "conflict" ? departmentConflict(details.error.details) : null;

  return (
    <div className="flex flex-col gap-6">
      <form onSubmit={saveDetails} noValidate className="flex max-w-xl flex-col gap-4">
        <FormAlert
          message={conflict ? t(`conflict.${conflict}`) : details.message}
          error={details.error}
        />
        {saved === "details" ? <Alert tone="success">{t("saved")}</Alert> : null}
        <TextField
          id={`${p}-name`}
          name={`${p}-name`}
          label={t("name")}
          maxLength={80}
          required
          defaultValue={department.name}
          error={details.fieldError("name")}
        />
        <TextAreaField
          id={`${p}-description`}
          name={`${p}-description`}
          label={t("description")}
          rows={2}
          maxLength={1000}
          defaultValue={department.description}
          error={details.fieldError("description")}
        />
        <TextAreaField
          id={`${p}-responsibilities`}
          name={`${p}-responsibilities`}
          label={t("responsibilities")}
          rows={3}
          maxLength={4000}
          defaultValue={department.responsibilities}
          error={details.fieldError("responsibilities")}
        />
        <SelectField
          id={`${p}-status`}
          name={`${p}-status`}
          label={t("status")}
          hint={t("statusHint")}
          defaultValue={department.status}
        >
          <option value="active">{t("active")}</option>
          <option value="archived">{t("archived")}</option>
        </SelectField>
        <div>
          <Button type="submit" disabled={details.pending}>
            {t("saveDetails")}
          </Button>
        </div>
      </form>

      <section aria-labelledby={`${p}-members`} className="flex max-w-xl flex-col gap-4">
        <h4 id={`${p}-members`} className="font-semibold">
          {t("members")}
        </h4>
        <FormAlert message={team.message} error={team.error} />
        {saved === "members" ? <Alert tone="success">{t("saved")}</Alert> : null}
        {team.fieldError("reports_to") ? (
          <p role="alert" className="text-danger text-sm">
            {team.fieldError("reports_to")}
          </p>
        ) : null}
        {rows.length === 0 ? <p className="text-text-muted text-sm">{t("noMembers")}</p> : null}
        {rows.map((r, i) => (
          <div key={r.agent_id} className="border-border flex flex-col gap-3 rounded-md border p-3">
            <p className="font-medium break-words">{nameOf.get(r.agent_id) ?? r.agent_id}</p>
            <div className="grid gap-3 sm:grid-cols-2">
              <TextField
                id={`${p}-title-${r.agent_id}`}
                label={t("title")}
                maxLength={100}
                value={r.title}
                onChange={(e) => change(i, { title: e.target.value })}
              />
              <SelectField
                id={`${p}-reports-${r.agent_id}`}
                label={t("reportsTo")}
                value={r.reports_to}
                onChange={(e) => change(i, { reports_to: e.target.value })}
              >
                <option value="">{t("reportsToNone")}</option>
                {rows
                  .filter((o) => o.agent_id !== r.agent_id)
                  .map((o) => (
                    <option key={o.agent_id} value={o.agent_id}>
                      {nameOf.get(o.agent_id) ?? o.agent_id}
                    </option>
                  ))}
              </SelectField>
            </div>
            <div>
              <Button type="button" variant="outline" size="sm" onClick={() => remove(i)}>
                {t("removeMember")}
              </Button>
            </div>
          </div>
        ))}
        {outside.length > 0 ? (
          <div className="flex flex-wrap items-end gap-2">
            <SelectField
              id={`${p}-add`}
              label={t("addMember")}
              value={adding}
              onChange={(e) => setAdding(e.target.value)}
            >
              <option value="">{t("chooseAgent")}</option>
              {outside.map((a) => (
                <option key={a.id} value={a.id}>
                  {a.name}
                </option>
              ))}
            </SelectField>
            <Button
              type="button"
              variant="outline"
              disabled={adding === ""}
              onClick={() => {
                setRows((rs) => [...rs, { agent_id: adding, title: "", reports_to: "" }]);
                setAdding("");
              }}
            >
              {t("add")}
            </Button>
          </div>
        ) : null}
        <div>
          <Button type="button" onClick={saveMembers} disabled={team.pending}>
            {t("saveMembers")}
          </Button>
        </div>
      </section>
    </div>
  );
}
