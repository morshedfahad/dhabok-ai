"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { SelectField, TextAreaField, TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { pickText } from "@dhabok/ui/localized";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useLocale, useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { LocalizedFields, readLocalized } from "@/components/modules/localized-fields";
import { adminFieldCodes } from "@/lib/field-codes";
import type { CapabilityView, DepartmentTemplateView, LanguageView, RoleSpec } from "@/lib/types";

const MAX_ROLES = 12;

const blank = (): RoleSpec => ({
  name: "",
  role: "",
  goal: "",
  background: "",
  capability_keys: [],
});

/** Add a department template, or change one (each save is a new version). */
export function DepartmentTemplateForm({
  template,
  languages,
  capabilities,
}: {
  template?: DepartmentTemplateView;
  languages: LanguageView[];
  capabilities: CapabilityView[];
}) {
  const t = useTranslations("departmentTemplates");
  const locale = useLocale();
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const [saved, setSaved] = useState(false);
  const [roles, setRoles] = useState<RoleSpec[]>(template?.roles ?? [blank()]);
  const p = template ? `dt-${template.id}` : "dt-new";
  const active = capabilities.filter((c) => c.status === "active");

  function change(i: number, patch: Partial<RoleSpec>) {
    setRoles((rs) => rs.map((r, j) => (j === i ? { ...r, ...patch } : r)));
  }

  function toggleKey(i: number, key: string, on: boolean) {
    const r = roles[i];
    if (!r) return;
    const keys = on ? [...r.capability_keys, key] : r.capability_keys.filter((k) => k !== key);
    change(i, { capability_keys: keys });
  }

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const element = event.currentTarget;
    const data = new FormData(element);
    const body = {
      name: readLocalized(data, `${p}-name`, languages),
      description: readLocalized(data, `${p}-description`, languages),
      roles: roles.filter((r) => r.name.trim() !== ""),
      status: String(data.get(`${p}-status`) ?? "active"),
      sort_order: Number(data.get(`${p}-sort`) ?? 0) || 0,
    };
    const ok = await form.submit(() =>
      template
        ? apiCall("PUT", `/admin/department-templates/${template.id}`, body)
        : apiCall("POST", "/admin/department-templates", body),
    );
    if (ok) {
      setSaved(true);
      if (!template) {
        element.reset();
        setRoles([blank()]);
      }
      router.refresh();
    }
  }

  const rolesError = form.fieldError("roles");

  return (
    <form onSubmit={onSubmit} noValidate className="flex max-w-2xl flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      {saved ? <Alert tone="success">{t("saved")}</Alert> : null}
      <LocalizedFields
        prefix={`${p}-name`}
        label={t("name")}
        languages={languages}
        value={template?.name ?? {}}
        error={form.fieldError("name")}
        required
        maxLength={80}
      />
      <LocalizedFields
        prefix={`${p}-description`}
        label={t("description")}
        languages={languages}
        value={template?.description ?? {}}
        error={form.fieldError("description")}
        maxLength={400}
      />
      <fieldset className="flex flex-col gap-3">
        <legend className="font-medium">{t("roles")}</legend>
        <p className="text-text-muted text-sm">{t("rolesHint")}</p>
        {rolesError ? (
          <p role="alert" className="text-danger text-sm">
            {rolesError}
          </p>
        ) : null}
        {roles.map((r, i) => (
          <div key={i} className="border-border flex flex-col gap-3 rounded-md border p-3">
            <p className="text-sm font-medium">
              {i === 0 ? t("leadRole") : t("roleNumber", { n: i + 1 })}
            </p>
            <div className="grid gap-3 sm:grid-cols-2">
              <TextField
                id={`${p}-role-${i}-name`}
                label={t("agentName")}
                maxLength={100}
                value={r.name}
                onChange={(e) => change(i, { name: e.target.value })}
              />
              <TextField
                id={`${p}-role-${i}-role`}
                label={t("role")}
                maxLength={100}
                value={r.role}
                onChange={(e) => change(i, { role: e.target.value })}
              />
            </div>
            <TextAreaField
              id={`${p}-role-${i}-goal`}
              label={t("goal")}
              rows={2}
              maxLength={1000}
              value={r.goal}
              onChange={(e) => change(i, { goal: e.target.value })}
            />
            <TextAreaField
              id={`${p}-role-${i}-background`}
              label={t("background")}
              rows={2}
              maxLength={2000}
              value={r.background}
              onChange={(e) => change(i, { background: e.target.value })}
            />
            {active.length > 0 ? (
              <fieldset className="flex flex-col gap-2">
                <legend className="text-sm font-medium">{t("capabilities")}</legend>
                <div className="flex flex-wrap gap-x-4 gap-y-2">
                  {active.map((c) => (
                    <label key={c.key} className="flex items-center gap-2 text-sm">
                      <input
                        type="checkbox"
                        checked={r.capability_keys.includes(c.key)}
                        onChange={(e) => toggleKey(i, c.key, e.target.checked)}
                        className="size-4 accent-[var(--color-primary)]"
                      />
                      {pickText(c.name, locale)}
                    </label>
                  ))}
                </div>
              </fieldset>
            ) : null}
            <div>
              <Button
                type="button"
                variant="outline"
                size="sm"
                onClick={() => setRoles((rs) => rs.filter((_, j) => j !== i))}
              >
                {t("removeRole")}
              </Button>
            </div>
          </div>
        ))}
        {roles.length < MAX_ROLES ? (
          <div>
            <Button
              type="button"
              variant="outline"
              size="sm"
              onClick={() => setRoles((rs) => [...rs, blank()])}
            >
              {t("addRole")}
            </Button>
          </div>
        ) : null}
      </fieldset>
      <SelectField
        id={`${p}-status`}
        name={`${p}-status`}
        label={t("status")}
        hint={t("statusHint")}
        defaultValue={template?.status ?? "active"}
        error={form.fieldError("status")}
      >
        <option value="active">{t("active")}</option>
        <option value="archived">{t("archived")}</option>
      </SelectField>
      <TextField
        id={`${p}-sort`}
        name={`${p}-sort`}
        type="number"
        inputMode="numeric"
        label={t("order")}
        defaultValue={template?.sort_order ?? 0}
      />
      <div>
        <Button type="submit" disabled={form.pending}>
          {form.pending ? t("saving") : template ? t("save") : t("add")}
        </Button>
      </div>
    </form>
  );
}
