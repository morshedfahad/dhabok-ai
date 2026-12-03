"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useFormatter, useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { adminFieldCodes } from "@/lib/field-codes";
import type { TemplateDetail, TemplatePreview, TemplateVersion } from "@/lib/types";

function TextArea({
  id,
  label,
  value,
  onChange,
  error,
  disabled,
  rows,
}: {
  id: string;
  label: string;
  value: string;
  onChange: (value: string) => void;
  error?: string | undefined;
  disabled: boolean;
  rows: number;
}) {
  return (
    <div className="flex flex-col gap-1.5">
      <label htmlFor={id} className="text-sm font-medium">
        {label}
      </label>
      <textarea
        id={id}
        name={id}
        rows={rows}
        value={value}
        disabled={disabled}
        spellCheck={false}
        onChange={(e) => onChange(e.target.value)}
        aria-invalid={error ? true : undefined}
        aria-describedby={error ? `${id}-error` : undefined}
        className="rounded-ui border-border bg-surface text-text aria-[invalid=true]:border-danger w-full border p-3 font-mono text-sm focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-[var(--focus)]"
      />
      {error ? (
        <p id={`${id}-error`} className="text-danger text-sm">
          {error}
        </p>
      ) : null}
    </div>
  );
}

/**
 * Edit the newest version of a template, preview it with example values, and
 * publish it as a new version. Older versions can be loaded back into the
 * editor and published again.
 */
export function TemplateEditor({
  template,
  canManage,
}: {
  template: TemplateDetail;
  canManage: boolean;
}) {
  const t = useTranslations("templates");
  const format = useFormatter();
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const latest = template.versions[0];
  const [subject, setSubject] = useState(latest?.subject ?? "");
  const [bodyText, setBodyText] = useState(latest?.body_text ?? "");
  const [bodyHtml, setBodyHtml] = useState(latest?.body_html ?? "");
  const [preview, setPreview] = useState<TemplatePreview | null>(null);
  const [published, setPublished] = useState<number | null>(null);
  const base = `/admin/email-templates/${encodeURIComponent(template.key)}/${encodeURIComponent(template.locale)}`;
  const draft = { subject, body_text: bodyText, body_html: bodyHtml };

  function load(version: TemplateVersion) {
    setSubject(version.subject);
    setBodyText(version.body_text);
    setBodyHtml(version.body_html);
    setPreview(null);
    setPublished(null);
    form.setError(null);
  }

  async function showPreview() {
    setPublished(null);
    const res = await form.submit(() => apiCall<TemplatePreview>("POST", `${base}/preview`, draft));
    setPreview(res?.data ?? null);
  }

  async function onPublish(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setPreview(null);
    const res = await form.submit(() =>
      apiCall<{ version: number }>("POST", base, { ...draft, based_on: latest?.version ?? 0 }),
    );
    if (res?.data) {
      setPublished(res.data.version);
      router.refresh();
    }
  }

  const conflict = form.error?.status === 409;

  return (
    <div className="flex flex-col gap-8">
      <form onSubmit={onPublish} noValidate className="flex flex-col gap-4">
        <h2 className="text-lg font-semibold">
          {canManage ? t("editTitle", { version: latest?.version ?? 0 }) : t("viewTitle")}
        </h2>
        <div className="flex flex-col gap-2">
          <p className="text-text-muted text-sm">{t("placeholdersIntro")}</p>
          <ul aria-label={t("placeholders")} className="flex flex-wrap gap-1.5">
            {template.placeholders.map((p) => (
              <li
                key={p}
                translate="no"
                className="rounded-ui bg-surface-muted px-2 py-0.5 font-mono text-xs"
              >
                {`{{${p}}}`}
              </li>
            ))}
          </ul>
        </div>
        {conflict ? (
          <Alert tone="danger">{t("changed")}</Alert>
        ) : (
          <FormAlert message={form.message} error={form.error} />
        )}
        {published !== null ? (
          <Alert tone="success">{t("published", { version: published })}</Alert>
        ) : null}
        <TextField
          id="subject"
          label={t("subject")}
          value={subject}
          onChange={(e) => setSubject(e.target.value)}
          maxLength={200}
          disabled={!canManage}
          spellCheck={false}
          error={form.fieldError("subject")}
        />
        <TextArea
          id="body_text"
          label={t("bodyText")}
          value={bodyText}
          onChange={setBodyText}
          disabled={!canManage}
          rows={10}
          error={form.fieldError("body_text")}
        />
        <TextArea
          id="body_html"
          label={t("bodyHtml")}
          value={bodyHtml}
          onChange={setBodyHtml}
          disabled={!canManage}
          rows={10}
          error={form.fieldError("body_html")}
        />
        <div className="flex flex-wrap gap-2">
          <Button variant="outline" onClick={showPreview} disabled={form.pending}>
            {t("preview")}
          </Button>
          {canManage ? (
            <Button type="submit" disabled={form.pending}>
              {form.pending ? t("publishing") : t("publish")}
            </Button>
          ) : null}
        </div>
        {canManage ? <p className="text-text-muted text-sm">{t("publishHint")}</p> : null}
      </form>

      {preview ? (
        <section aria-labelledby="preview-title" className="flex flex-col gap-3">
          <h2 id="preview-title" className="text-lg font-semibold">
            {t("previewTitle")}
          </h2>
          <p className="text-text-muted text-sm">{t("previewIntro")}</p>
          <p className="text-sm">
            <span className="font-medium">{t("subject")}:</span>{" "}
            <span data-testid="preview-subject">{preview.subject}</span>
          </p>
          {/* An empty sandbox: the email's HTML can't run scripts, submit
              forms or reach this page. */}
          <iframe
            title={t("previewHtml")}
            sandbox=""
            srcDoc={preview.body_html}
            className="rounded-ui border-border h-80 w-full border bg-white"
          />
          <details>
            <summary className="cursor-pointer text-sm font-medium">{t("previewText")}</summary>
            <pre className="rounded-ui bg-surface-muted mt-2 p-3 text-sm break-words whitespace-pre-wrap">
              {preview.body_text}
            </pre>
          </details>
        </section>
      ) : null}

      <section aria-labelledby="history-title" className="flex flex-col gap-3">
        <h2 id="history-title" className="text-lg font-semibold">
          {t("history")}
        </h2>
        <ul className="flex flex-col gap-2">
          {template.versions.map((v, i) => (
            <li
              key={v.version}
              className="rounded-ui border-border flex flex-wrap items-center justify-between gap-3 border p-3"
            >
              <div className="flex min-w-0 flex-col gap-1">
                <span className="text-sm font-medium">
                  {t("versionLabel", { version: v.version })}
                  {i === 0 ? ` · ${t("inUse")}` : ""}
                </span>
                <span className="text-text-muted text-sm">
                  {format.dateTime(new Date(v.published_at), {
                    dateStyle: "medium",
                    timeStyle: "short",
                  })}
                  {" · "}
                  {v.published_by_name ?? t("builtIn")}
                </span>
                <span className="text-text-muted text-sm break-words">{v.subject}</span>
              </div>
              {canManage && i > 0 ? (
                <Button variant="outline" size="sm" onClick={() => load(v)}>
                  {t("useVersion", { version: v.version })}
                </Button>
              ) : null}
            </li>
          ))}
        </ul>
      </section>
    </div>
  );
}
