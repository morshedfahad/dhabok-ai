"use client";

import { Upload } from "lucide-react";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useId, useRef, useState, type ChangeEvent } from "react";

import { apiCall, apiUpload } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { webFieldCodes } from "@/lib/field-codes";
import type { KnowledgeDocument, KnowledgeRules } from "@/lib/types";

/** The extension of a file name, lowercase, or "" when it has none. */
export function extensionOf(name: string): string {
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
}

/**
 * Why a file can't be uploaded, checked before sending it (the server
 * checks again): `type_not_allowed`, `too_large`, or null when it may go.
 */
export function precheck(
  file: { name: string; size: number },
  rules: KnowledgeRules,
): "type_not_allowed" | "too_large" | null {
  if (!rules.file_types.includes(extensionOf(file.name))) return "type_not_allowed";
  if (file.size > rules.max_file_mb * 1024 * 1024) return "too_large";
  return null;
}

/** Picks a file and uploads it; the page shows it once it is read. */
export function UploadDocument({
  tenantId,
  workspaceId,
  workspaceName,
  rules,
}: {
  tenantId: string;
  workspaceId: string;
  workspaceName: string;
  rules: KnowledgeRules;
}) {
  const t = useTranslations("knowledge");
  const tf = useTranslations("fieldErrors");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: webFieldCodes });
  const input = useRef<HTMLInputElement>(null);
  const hintId = useId();
  const [local, setLocal] = useState<string | null>(null);
  const [added, setAdded] = useState<string | null>(null);

  async function onPick(event: ChangeEvent<HTMLInputElement>) {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (!file) return;
    setAdded(null);
    const problem = precheck(file, rules);
    if (problem) {
      form.setError(null);
      setLocal(tf(`file.${problem}`));
      return;
    }
    setLocal(null);
    const res = await form.submit(() =>
      apiUpload<KnowledgeDocument>(
        "POST",
        `/tenants/${tenantId}/workspaces/${workspaceId}/knowledge?name=${encodeURIComponent(file.name)}`,
        file,
      ),
    );
    if (res) {
      setAdded(res.data.name);
      router.refresh();
    }
  }

  const fieldError = form.fieldError("file");
  const problem = local ?? fieldError ?? null;

  return (
    <div className="flex flex-col items-start gap-2">
      <input
        ref={input}
        type="file"
        className="sr-only"
        tabIndex={-1}
        aria-hidden
        accept={rules.file_types.map((x) => `.${x}`).join(",")}
        onChange={onPick}
      />
      <Button
        onClick={() => input.current?.click()}
        disabled={form.pending}
        aria-describedby={hintId}
        aria-label={t("uploadIn", { workspace: workspaceName })}
      >
        <Upload aria-hidden className="size-4" />
        {form.pending ? t("reading") : t("upload")}
      </Button>
      <p id={hintId} className="text-text-muted text-sm">
        {t("uploadHint", {
          types: rules.file_types.map((x) => x.toUpperCase()).join(", "),
          size: rules.max_file_mb,
        })}
      </p>
      {problem ? (
        <p role="alert" className="text-danger text-sm">
          {problem}
        </p>
      ) : (
        <FormAlert message={form.message} error={form.error} />
      )}
      {added ? (
        <p role="status" className="text-success text-sm">
          {t("added", { name: added })}
        </p>
      ) : null}
    </div>
  );
}

/** Removes a document after asking. */
export function RemoveDocument({
  tenantId,
  workspaceId,
  document,
}: {
  tenantId: string;
  workspaceId: string;
  document: { id: string; name: string };
}) {
  const t = useTranslations("knowledge");
  const router = useRouter();
  const form = useApiForm();

  async function remove() {
    if (!window.confirm(t("removeConfirm", { name: document.name }))) return;
    const res = await form.submit(() =>
      apiCall("DELETE", `/tenants/${tenantId}/workspaces/${workspaceId}/knowledge/${document.id}`),
    );
    if (res) router.refresh();
  }

  return (
    <div className="flex flex-col items-start gap-1">
      <Button
        variant="outline"
        size="sm"
        onClick={remove}
        disabled={form.pending}
        aria-label={t("removeLabel", { name: document.name })}
      >
        {t("remove")}
      </Button>
      {form.message ? (
        <p role="alert" className="text-danger text-sm">
          {form.message}
        </p>
      ) : null}
    </div>
  );
}
