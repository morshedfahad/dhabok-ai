"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { SelectField, TextAreaField, TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { Trash2 } from "lucide-react";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { LocalizedFields, readLocalized } from "@/components/modules/localized-fields";
import { adminFieldCodes } from "@/lib/field-codes";
import type { LanguageView, ToolParam, ToolView } from "@/lib/types";

const TYPES: ToolParam["type"][] = ["string", "number", "integer", "boolean"];
const blank = (): ToolParam => ({ name: "", type: "string", description: "", required: false });

/** Add a tool, or change one. The secret is never shown; leave it empty to keep it. */
export function ToolForm({ tool, languages }: { tool?: ToolView; languages: LanguageView[] }) {
  const t = useTranslations("tools");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const [saved, setSaved] = useState(false);
  const [params, setParams] = useState<ToolParam[]>(tool?.parameters ?? []);
  const p = tool ? `tool-${tool.id}` : "tool-new";
  // Built-in Google tools: only names, description, order and the switch change.
  const builtin = tool !== undefined && tool.kind !== "http";

  function change(i: number, patch: Partial<ToolParam>) {
    setParams((all) => all.map((x, j) => (j === i ? { ...x, ...patch } : x)));
  }

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const element = event.currentTarget;
    const data = new FormData(element);
    const text = (name: string) => String(data.get(`${p}-${name}`) ?? "").trim();
    const header = text("header");
    const body = builtin
      ? {
          ...tool,
          name: readLocalized(data, `${p}-name`, languages),
          summary: readLocalized(data, `${p}-summary`, languages),
          description: text("description"),
          enabled: data.get(`${p}-enabled`) === "on",
          requires_approval: data.get(`${p}-approval`) === "on",
          sort_order: Number(data.get(`${p}-sort`) ?? 0) || 0,
        }
      : {
          key: text("key"),
          name: readLocalized(data, `${p}-name`, languages),
          summary: readLocalized(data, `${p}-summary`, languages),
          description: text("description"),
          method: text("method"),
          url_template: text("url"),
          parameters: params.map((x) => ({
            ...x,
            name: x.name.trim(),
            description: x.description.trim(),
          })),
          secret_header: header || null,
          secret_value: text("secret") || null,
          enabled: data.get(`${p}-enabled`) === "on",
          requires_approval: data.get(`${p}-approval`) === "on",
          sort_order: Number(data.get(`${p}-sort`) ?? 0) || 0,
        };
    const ok = await form.submit(() =>
      tool
        ? apiCall("PUT", `/admin/tools/${tool.id}`, body)
        : apiCall("POST", "/admin/tools", body),
    );
    if (ok) {
      setSaved(true);
      if (!tool) {
        element.reset();
        setParams([]);
      }
      router.refresh();
    }
  }

  const paramsError = form.fieldError("parameters");

  return (
    <form onSubmit={onSubmit} noValidate className="flex max-w-2xl flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      {saved ? <Alert tone="success">{t("saved")}</Alert> : null}
      {builtin ? <Alert tone="info">{t("builtinNote")}</Alert> : null}
      {builtin ? null : (
        <TextField
          id={`${p}-key`}
          name={`${p}-key`}
          label={t("key")}
          hint={t("keyHint")}
          defaultValue={tool?.key ?? ""}
          maxLength={48}
          required
          error={form.fieldError("key")}
        />
      )}
      <LocalizedFields
        prefix={`${p}-name`}
        label={t("name")}
        languages={languages}
        value={tool?.name ?? {}}
        error={form.fieldError("name")}
        required
        maxLength={80}
      />
      <LocalizedFields
        prefix={`${p}-summary`}
        label={t("summary")}
        languages={languages}
        value={tool?.summary ?? {}}
        error={form.fieldError("summary")}
        maxLength={400}
      />
      <TextAreaField
        id={`${p}-description`}
        name={`${p}-description`}
        label={t("description")}
        hint={t("descriptionHint")}
        rows={3}
        maxLength={1000}
        required
        defaultValue={tool?.description ?? ""}
        error={form.fieldError("description")}
      />
      {builtin ? null : (
        <>
          <SelectField
            id={`${p}-method`}
            name={`${p}-method`}
            label={t("method")}
            hint={t("methodHint")}
            defaultValue={tool?.method ?? "GET"}
            error={form.fieldError("method")}
          >
            <option value="GET">GET</option>
            <option value="POST">POST</option>
          </SelectField>
          <TextField
            id={`${p}-url`}
            name={`${p}-url`}
            label={t("url")}
            hint={t("urlHint", { example: "https://api.example.com/weather/{city}" })}
            defaultValue={tool?.url_template ?? ""}
            maxLength={2000}
            required
            dir="ltr"
            error={form.fieldError("url_template")}
          />
          <fieldset className="flex flex-col gap-3">
            <legend className="font-medium">{t("parameters")}</legend>
            <p className="text-text-muted text-sm">{t("parametersHint")}</p>
            {paramsError ? (
              <p role="alert" className="text-danger text-sm">
                {paramsError}
              </p>
            ) : null}
            <ol className="flex flex-col gap-3">
              {params.map((param, i) => (
                <li key={i} className="border-border flex flex-col gap-3 rounded-md border p-3">
                  <div className="flex items-center justify-between gap-2">
                    <h3 className="font-semibold">{t("parameter", { n: i + 1 })}</h3>
                    <Button
                      variant="outline"
                      size="sm"
                      onClick={() => setParams((all) => all.filter((_, j) => j !== i))}
                      aria-label={t("removeParameter", { n: i + 1 })}
                    >
                      <Trash2 aria-hidden className="size-4" />
                    </Button>
                  </div>
                  <TextField
                    id={`${p}-param-${i}-name`}
                    label={t("paramName")}
                    hint={t("paramNameHint")}
                    maxLength={32}
                    value={param.name}
                    onChange={(e) => change(i, { name: e.target.value })}
                  />
                  <SelectField
                    id={`${p}-param-${i}-type`}
                    label={t("paramType")}
                    value={param.type}
                    onChange={(e) => change(i, { type: e.target.value as ToolParam["type"] })}
                  >
                    {TYPES.map((type) => (
                      <option key={type} value={type}>
                        {t(`types.${type}`)}
                      </option>
                    ))}
                  </SelectField>
                  <TextField
                    id={`${p}-param-${i}-description`}
                    label={t("paramDescription")}
                    maxLength={500}
                    value={param.description}
                    onChange={(e) => change(i, { description: e.target.value })}
                  />
                  <label className="flex items-center gap-3">
                    <input
                      type="checkbox"
                      checked={param.required}
                      onChange={(e) => change(i, { required: e.target.checked })}
                      className="size-4 accent-[var(--color-primary)]"
                    />
                    <span>{t("paramRequired")}</span>
                  </label>
                </li>
              ))}
            </ol>
            <div>
              <Button
                variant="outline"
                onClick={() => setParams((all) => [...all, blank()])}
                disabled={params.length >= 20}
              >
                {t("addParameter")}
              </Button>
            </div>
          </fieldset>
          <TextField
            id={`${p}-header`}
            name={`${p}-header`}
            label={t("secretHeader")}
            hint={t("secretHeaderHint")}
            defaultValue={tool?.secret_header ?? ""}
            maxLength={64}
            dir="ltr"
            error={form.fieldError("secret_header")}
          />
          <TextField
            id={`${p}-secret`}
            name={`${p}-secret`}
            type="password"
            autoComplete="off"
            label={t("secretValue")}
            hint={tool?.has_secret ? t("secretKeepHint") : t("secretValueHint")}
            maxLength={4096}
            error={form.fieldError("secret_value")}
          />
        </>
      )}
      <TextField
        id={`${p}-sort`}
        name={`${p}-sort`}
        type="number"
        inputMode="numeric"
        label={t("order")}
        hint={t("orderHint")}
        defaultValue={tool?.sort_order ?? 0}
      />
      <label className="flex items-start gap-3">
        <input
          type="checkbox"
          name={`${p}-enabled`}
          defaultChecked={tool?.enabled ?? false}
          className="mt-1 size-4 accent-[var(--color-primary)]"
        />
        <span className="flex flex-col">
          <span className="font-medium">{t("enabled")}</span>
          <span className="text-text-muted text-sm">{t("enabledHint")}</span>
        </span>
      </label>
      <label className="flex items-start gap-3">
        <input
          type="checkbox"
          name={`${p}-approval`}
          defaultChecked={tool?.requires_approval ?? false}
          className="mt-1 size-4 accent-[var(--color-primary)]"
        />
        <span className="flex flex-col">
          <span className="font-medium">{t("requiresApproval")}</span>
          <span className="text-text-muted text-sm">{t("requiresApprovalHint")}</span>
        </span>
      </label>
      <div>
        <Button type="submit" disabled={form.pending}>
          {form.pending ? t("saving") : tool ? t("save") : t("add")}
        </Button>
      </div>
    </form>
  );
}
