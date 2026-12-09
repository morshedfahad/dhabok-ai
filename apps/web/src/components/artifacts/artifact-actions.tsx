"use client";

import { Upload } from "lucide-react";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useRef, useState, type ChangeEvent, type FormEvent } from "react";

import { Alert } from "@dhabok/ui/alert";
import { apiCall, apiUpload } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { SelectField, TextAreaField, TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { webFieldCodes } from "@/lib/field-codes";
import type { ArtifactDetail } from "@/lib/types";

const TEXT_MAX = 200_000;

/** Adds a text artifact, then opens it. */
export function NewTextArtifact({
  tenantId,
  workspaceId,
}: {
  tenantId: string;
  workspaceId: string;
}) {
  const t = useTranslations("artifacts");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: webFieldCodes });
  const [name, setName] = useState("");
  const [category, setCategory] = useState("");
  const [body, setBody] = useState("");
  const p = `artifact-new-${workspaceId}`;

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const res = await form.submit(() =>
      apiCall<ArtifactDetail>("POST", `/tenants/${tenantId}/workspaces/${workspaceId}/artifacts`, {
        name,
        category: category || null,
        body,
      }),
    );
    if (res?.data)
      router.push(`/orgs/${tenantId}/artifacts/${workspaceId}/${res.data.artifact.id}`);
  }

  return (
    <form onSubmit={onSubmit} noValidate className="flex max-w-2xl flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      <div className="grid gap-4 sm:grid-cols-2">
        <TextField
          id={`${p}-name`}
          label={t("name")}
          maxLength={200}
          required
          value={name}
          onChange={(e) => setName(e.target.value)}
          error={form.fieldError("name")}
        />
        <TextField
          id={`${p}-category`}
          label={t("category")}
          hint={t("categoryHint")}
          maxLength={40}
          value={category}
          onChange={(e) => setCategory(e.target.value)}
          error={form.fieldError("category")}
        />
      </div>
      <TextAreaField
        id={`${p}-body`}
        label={t("text")}
        rows={8}
        maxLength={TEXT_MAX}
        required
        value={body}
        onChange={(e) => setBody(e.target.value)}
        error={form.fieldError("body")}
      />
      <div>
        <Button type="submit" disabled={form.pending || !name.trim() || !body.trim()}>
          {t("createText")}
        </Button>
      </div>
    </form>
  );
}

/** Uploads a file: a new artifact, or a new version of `artifactId`. */
export function UploadArtifact({
  tenantId,
  workspaceId,
  artifactId,
  maxMb,
}: {
  tenantId: string;
  workspaceId: string;
  artifactId?: string;
  maxMb: number | null;
}) {
  const t = useTranslations("artifacts");
  const tf = useTranslations("fieldErrors");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: webFieldCodes });
  const input = useRef<HTMLInputElement>(null);
  const [local, setLocal] = useState<string | null>(null);
  const [note, setNote] = useState("");

  async function onPick(event: ChangeEvent<HTMLInputElement>) {
    const file = event.target.files?.[0];
    event.target.value = "";
    if (!file) return;
    if (maxMb !== null && file.size > maxMb * 1024 * 1024) {
      setLocal(tf("file.too_large"));
      return;
    }
    setLocal(null);
    const base = `/tenants/${tenantId}/workspaces/${workspaceId}/artifacts`;
    const query = `name=${encodeURIComponent(file.name)}&note=${encodeURIComponent(note)}`;
    const res = await form.submit(() =>
      apiUpload<ArtifactDetail>(
        "POST",
        artifactId ? `${base}/${artifactId}/upload?${query}` : `${base}/upload?${query}`,
        file,
      ),
    );
    if (res?.data) {
      setNote("");
      if (artifactId) router.refresh();
      else router.push(`/orgs/${tenantId}/artifacts/${workspaceId}/${res.data.artifact.id}`);
    }
  }

  const tooBig = form.error?.status === 413 ? tf("file.too_large") : null;
  const problem = local ?? tooBig ?? form.fieldError("file") ?? null;

  return (
    <div className="flex max-w-xl flex-col items-start gap-3">
      {artifactId ? (
        <TextField
          id={`upload-note-${artifactId}`}
          label={t("note")}
          maxLength={500}
          value={note}
          onChange={(e) => setNote(e.target.value)}
        />
      ) : null}
      <input
        ref={input}
        type="file"
        className="sr-only"
        tabIndex={-1}
        aria-hidden
        onChange={onPick}
      />
      <Button variant="outline" onClick={() => input.current?.click()} disabled={form.pending}>
        <Upload aria-hidden className="size-4" />
        {form.pending ? t("uploading") : artifactId ? t("uploadVersion") : t("uploadFile")}
      </Button>
      {maxMb !== null ? (
        <p className="text-text-muted text-sm">{t("uploadHint", { size: maxMb })}</p>
      ) : null}
      {problem ? (
        <p role="alert" className="text-danger text-sm">
          {problem}
        </p>
      ) : (
        <FormAlert message={form.message} error={form.error} />
      )}
    </div>
  );
}

/** Changes a text artifact: each save is a new version. */
export function EditText({
  tenantId,
  workspaceId,
  detail,
}: {
  tenantId: string;
  workspaceId: string;
  detail: ArtifactDetail;
}) {
  const t = useTranslations("artifacts");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: webFieldCodes });
  const [body, setBody] = useState(detail.text ?? "");
  const [note, setNote] = useState("");
  const [saved, setSaved] = useState(false);
  const a = detail.artifact;

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const res = await form.submit(() =>
      apiCall("POST", `/tenants/${tenantId}/workspaces/${workspaceId}/artifacts/${a.id}/versions`, {
        body,
        note,
        base_version: a.current_version,
      }),
    );
    if (res) {
      setNote("");
      setSaved(true);
      router.refresh();
    }
  }

  const changed = form.error?.code === "conflict";

  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
      <FormAlert message={changed ? t("changedMeanwhile") : form.message} error={form.error} />
      {saved ? <Alert tone="success">{t("savedVersion")}</Alert> : null}
      <TextAreaField
        id={`edit-${a.id}`}
        label={t("text")}
        rows={14}
        maxLength={TEXT_MAX}
        value={body}
        onChange={(e) => setBody(e.target.value)}
        error={form.fieldError("body")}
      />
      <TextField
        id={`edit-note-${a.id}`}
        label={t("note")}
        hint={t("noteHint")}
        maxLength={500}
        value={note}
        onChange={(e) => setNote(e.target.value)}
        error={form.fieldError("note")}
      />
      <div>
        <Button type="submit" disabled={form.pending || body === (detail.text ?? "")}>
          {t("saveVersion")}
        </Button>
      </div>
    </form>
  );
}

/** Renames, recategorizes or archives an artifact. */
export function ArtifactSettings({
  tenantId,
  workspaceId,
  detail,
}: {
  tenantId: string;
  workspaceId: string;
  detail: ArtifactDetail;
}) {
  const t = useTranslations("artifacts");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: webFieldCodes });
  const [saved, setSaved] = useState(false);
  const a = detail.artifact;
  const p = `settings-${a.id}`;

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const data = new FormData(event.currentTarget);
    const res = await form.submit(() =>
      apiCall("PUT", `/tenants/${tenantId}/workspaces/${workspaceId}/artifacts/${a.id}`, {
        name: String(data.get(`${p}-name`) ?? ""),
        category: String(data.get(`${p}-category`) ?? "") || null,
        status: String(data.get(`${p}-status`) ?? "active"),
      }),
    );
    if (res) {
      setSaved(true);
      router.refresh();
    }
  }

  return (
    <form onSubmit={onSubmit} noValidate className="flex max-w-xl flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      {saved ? <Alert tone="success">{t("saved")}</Alert> : null}
      <TextField
        id={`${p}-name`}
        name={`${p}-name`}
        label={t("name")}
        maxLength={200}
        required
        defaultValue={a.name}
        error={form.fieldError("name")}
      />
      <TextField
        id={`${p}-category`}
        name={`${p}-category`}
        label={t("category")}
        maxLength={40}
        defaultValue={a.category}
        error={form.fieldError("category")}
      />
      <SelectField
        id={`${p}-status`}
        name={`${p}-status`}
        label={t("status")}
        hint={t("statusHint")}
        defaultValue={a.status}
      >
        <option value="active">{t("active")}</option>
        <option value="archived">{t("archived")}</option>
      </SelectField>
      <div>
        <Button type="submit" variant="outline" disabled={form.pending}>
          {t("saveSettings")}
        </Button>
      </div>
    </form>
  );
}
