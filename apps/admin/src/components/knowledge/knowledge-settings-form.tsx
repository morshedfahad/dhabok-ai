"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { adminFieldCodes } from "@/lib/field-codes";
import type { KnowledgeSettings } from "@/lib/types";

/** Every kind of file the platform can read, in display order. */
export const FILE_TYPES = ["txt", "md", "csv", "pdf", "docx"] as const;

/** Which files organizations may upload, and how much they may store. */
export function KnowledgeSettingsForm({
  settings,
  canManage,
}: {
  settings: KnowledgeSettings;
  canManage: boolean;
}) {
  const t = useTranslations("knowledge");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const [types, setTypes] = useState<string[]>(settings.file_types);
  const [maxFile, setMaxFile] = useState(String(settings.max_file_mb));
  const [storage, setStorage] = useState(String(settings.storage_mb_per_org));
  const [saved, setSaved] = useState(false);

  function toggle(kind: string, on: boolean) {
    setTypes((now) => (on ? [...now, kind] : now.filter((x) => x !== kind)));
  }

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const ok = await form.submit(() =>
      apiCall<KnowledgeSettings>("PUT", "/admin/knowledge/settings", {
        file_types: types,
        // Not a whole number: sent as is, so the server names the field.
        max_file_mb: Number(maxFile),
        storage_mb_per_org: Number(storage),
      }),
    );
    if (ok) {
      setSaved(true);
      router.refresh();
    }
  }

  const typesError = form.fieldError("file_types");

  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      {saved ? <Alert tone="success">{t("saved")}</Alert> : null}
      <fieldset disabled={!canManage} className="flex flex-col gap-4">
        <legend className="sr-only">{t("settings")}</legend>
        <fieldset
          className="flex flex-col gap-2"
          aria-describedby={typesError ? "file_types-hint file_types-error" : "file_types-hint"}
        >
          <legend className="font-medium">{t("fileTypes")}</legend>
          <p id="file_types-hint" className="text-text-muted text-sm">
            {t("fileTypesHint")}
          </p>
          {FILE_TYPES.map((kind) => (
            <label key={kind} className="flex items-center gap-3">
              <input
                type="checkbox"
                name={`type-${kind}`}
                checked={types.includes(kind)}
                onChange={(e) => toggle(kind, e.target.checked)}
                className="size-4 accent-[var(--color-primary)]"
              />
              <span>{t(`type.${kind}`)}</span>
            </label>
          ))}
          {typesError ? (
            <p id="file_types-error" className="text-danger text-sm">
              {typesError}
            </p>
          ) : null}
        </fieldset>
        <TextField
          id="max_file_mb"
          label={t("maxFile")}
          hint={t("maxFileHint")}
          inputMode="numeric"
          value={maxFile}
          onChange={(e) => setMaxFile(e.target.value)}
          error={form.fieldError("max_file_mb")}
        />
        <TextField
          id="storage_mb_per_org"
          label={t("storage")}
          hint={t("storageHint")}
          inputMode="numeric"
          value={storage}
          onChange={(e) => setStorage(e.target.value)}
          error={form.fieldError("storage_mb_per_org")}
        />
      </fieldset>
      {canManage ? (
        <div>
          <Button type="submit" disabled={form.pending}>
            {form.pending ? t("saving") : t("save")}
          </Button>
        </div>
      ) : null}
    </form>
  );
}
