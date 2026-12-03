"use client";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { pickText } from "@dhabok/ui/localized";
import { formString, useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useLocale, useTranslations } from "next-intl";
import type { FormEvent } from "react";

import { adminFieldCodes } from "@/lib/field-codes";
import type { AdminModuleView, BundleView, LanguageView } from "@/lib/types";

import { LocalizedFields, readLocalized } from "./localized-fields";

/** Create a bundle (no `bundle`) or change one. */
export function BundleForm({
  bundle,
  modules,
  languages,
}: {
  bundle?: BundleView | undefined;
  modules: AdminModuleView[];
  languages: LanguageView[];
}) {
  const t = useTranslations("bundles");
  const locale = useLocale();
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const creating = !bundle;

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const data = new FormData(event.currentTarget);
    const body = {
      key: creating ? formString(data, "key") : undefined,
      name: readLocalized(data, "name", languages),
      description: readLocalized(data, "description", languages),
      modules: data.getAll("modules").map(String),
      is_default: data.get("is_default") === "on",
      status: creating ? "active" : formString(data, "status"),
      sort_order: Number(data.get("sort_order") ?? 0) || 0,
    };
    const ok = await form.submit(() =>
      creating
        ? apiCall("POST", "/admin/bundles", body)
        : apiCall("PUT", `/admin/bundles/${bundle.id}`, body),
    );
    if (ok) {
      router.push("/bundles");
      router.refresh();
    }
  }

  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-5">
      <FormAlert message={form.message} error={form.error} />
      {creating ? (
        <TextField
          id="key"
          label={t("key")}
          hint={t("keyHint")}
          maxLength={40}
          autoComplete="off"
          spellCheck={false}
          translate="no"
          className="font-mono"
          required
          error={form.fieldError("key")}
        />
      ) : null}
      <LocalizedFields
        prefix="name"
        label={t("name")}
        languages={languages}
        value={bundle?.name ?? {}}
        error={form.fieldError("name")}
        required
        maxLength={80}
      />
      <LocalizedFields
        prefix="description"
        label={t("description")}
        languages={languages}
        value={bundle?.description ?? {}}
        error={form.fieldError("description")}
        multiline
        maxLength={400}
      />
      <fieldset className="flex flex-col gap-2">
        <legend className="mb-1 text-sm font-semibold">{t("modules")}</legend>
        {form.fieldError("modules") ? (
          <p className="text-danger text-sm">{form.fieldError("modules")}</p>
        ) : null}
        {modules.map((m) => (
          <label key={m.key} className="flex items-start gap-3">
            <input
              type="checkbox"
              name="modules"
              value={m.key}
              defaultChecked={bundle?.modules.includes(m.key) ?? false}
              className="mt-1 size-4 accent-[var(--color-primary)]"
            />
            <span className="flex flex-col">
              <span className="font-medium">{pickText(m.name, locale)}</span>
              <span className="text-text-muted text-sm">
                {m.shipped ? t("inThisVersion") : t("comingLater")}
              </span>
            </span>
          </label>
        ))}
      </fieldset>
      <label className="flex items-start gap-3">
        <input
          type="checkbox"
          name="is_default"
          defaultChecked={bundle?.is_default ?? false}
          className="mt-1 size-4 accent-[var(--color-primary)]"
        />
        <span className="flex flex-col">
          <span className="font-medium">{t("isDefault")}</span>
          <span className="text-text-muted text-sm">{t("isDefaultHint")}</span>
          {form.fieldError("is_default") ? (
            <span className="text-danger text-sm">{form.fieldError("is_default")}</span>
          ) : null}
        </span>
      </label>
      {!creating ? (
        <fieldset className="flex flex-col gap-2">
          <legend className="mb-1 text-sm font-semibold">{t("status")}</legend>
          {(["active", "archived"] as const).map((s) => (
            <label key={s} className="flex items-start gap-3">
              <input
                type="radio"
                name="status"
                value={s}
                defaultChecked={bundle.status === s}
                className="mt-1 size-4 accent-[var(--color-primary)]"
              />
              <span className="flex flex-col">
                <span className="font-medium">{t(`statuses.${s}`)}</span>
                <span className="text-text-muted text-sm">{t(`statusHints.${s}`)}</span>
              </span>
            </label>
          ))}
        </fieldset>
      ) : null}
      <TextField
        id="sort_order"
        type="number"
        inputMode="numeric"
        label={t("order")}
        hint={t("orderHint")}
        defaultValue={bundle?.sort_order ?? 0}
        className="max-w-32"
      />
      <div className="flex flex-wrap gap-2">
        <Button type="submit" disabled={form.pending}>
          {form.pending ? t("saving") : creating ? t("create") : t("save")}
        </Button>
        <Button variant="ghost" onClick={() => router.push("/bundles")}>
          {t("cancel")}
        </Button>
      </div>
    </form>
  );
}
