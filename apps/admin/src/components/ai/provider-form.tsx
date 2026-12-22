"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { SelectField, TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { formRaw, formString, useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { adminFieldCodes } from "@/lib/field-codes";
import type { ProviderView } from "@/lib/types";

/** The catalogue key naming each provider kind. */
export const PROVIDER_LABEL = {
  azure_openai: "azure",
  azure_speech: "azureSpeech",
  openai: "openai",
  anthropic: "anthropic",
} as const;

/**
 * Connect an Azure OpenAI or Azure Speech resource, OpenAI or Anthropic, or change one. The saved key is never
 * shown: leave the field empty to keep it.
 */
export function ProviderForm({ provider }: { provider?: ProviderView }) {
  const t = useTranslations("ai");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const [saved, setSaved] = useState(false);
  const p = provider ? `provider-${provider.id}` : "provider-new";
  const [kind, setKind] = useState<ProviderView["kind"]>(provider?.kind ?? "azure_openai");
  const speech = kind === "azure_speech";
  // OpenAI and Anthropic have one address and no API version.
  const direct = kind === "openai" || kind === "anthropic";

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const element = event.currentTarget;
    const data = new FormData(element);
    const key = formRaw(data, `${p}-key`);
    const common = {
      name: formString(data, `${p}-name`),
      endpoint: formString(data, `${p}-endpoint`),
      api_version: speech || direct ? null : formString(data, `${p}-version`) || null,
    };
    const ok = await form.submit(() =>
      provider
        ? apiCall("PUT", `/admin/ai/providers/${provider.id}`, {
            ...common,
            enabled: data.get(`${p}-enabled`) === "on",
            api_key: key === "" ? null : key,
          })
        : apiCall("POST", "/admin/ai/providers", { ...common, kind, api_key: key }),
    );
    if (ok) {
      setSaved(true);
      element.reset();
      router.refresh();
    }
  }

  return (
    <form onSubmit={onSubmit} noValidate className="flex max-w-xl flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      {saved ? <Alert tone="success">{t("saved")}</Alert> : null}
      {provider ? null : (
        <SelectField
          id={`${p}-kind`}
          label={t("providerKind")}
          hint={t("providerKindHint")}
          value={kind}
          onChange={(e) => setKind(e.target.value as ProviderView["kind"])}
          error={form.fieldError("kind")}
        >
          <option value="azure_openai">{t("azure")}</option>
          <option value="azure_speech">{t("azureSpeech")}</option>
          <option value="openai">{t("openai")}</option>
          <option value="anthropic">{t("anthropic")}</option>
        </SelectField>
      )}
      <TextField
        key={`name-${kind}`}
        id={`${p}-name`}
        label={t("providerName")}
        hint={t("providerNameHint")}
        defaultValue={provider?.name ?? t(PROVIDER_LABEL[kind])}
        maxLength={80}
        required
        error={form.fieldError("name")}
      />
      <TextField
        id={`${p}-endpoint`}
        type="url"
        label={t("endpoint")}
        key={`endpoint-${kind}`}
        hint={
          speech ? t("endpointHintSpeech") : direct ? t("endpointHintDirect") : t("endpointHint")
        }
        defaultValue={provider?.endpoint ?? ""}
        placeholder={
          speech
            ? "https://southeastasia.api.cognitive.microsoft.com"
            : kind === "openai"
              ? "https://api.openai.com"
              : kind === "anthropic"
                ? "https://api.anthropic.com"
                : "https://your-resource.openai.azure.com"
        }
        autoComplete="off"
        spellCheck={false}
        required={!direct}
        error={form.fieldError("endpoint")}
      />
      {speech || direct ? null : (
        <TextField
          id={`${p}-version`}
          label={t("apiVersion")}
          hint={t("apiVersionHint")}
          defaultValue={provider?.api_version ?? ""}
          autoComplete="off"
          spellCheck={false}
          className="max-w-64"
          error={form.fieldError("api_version")}
        />
      )}
      <TextField
        id={`${p}-key`}
        type="password"
        label={t("apiKey")}
        hint={provider ? t("apiKeyKept") : t("apiKeyHint")}
        autoComplete="new-password"
        required={!provider}
        error={form.fieldError("api_key")}
      />
      {provider ? (
        <label className="flex items-start gap-3">
          <input
            type="checkbox"
            name={`${p}-enabled`}
            defaultChecked={provider.enabled}
            className="mt-1 size-4 accent-[var(--color-primary)]"
          />
          <span className="flex flex-col">
            <span className="font-medium">{t("providerEnabled")}</span>
            <span className="text-text-muted text-sm">{t("providerEnabledHint")}</span>
          </span>
        </label>
      ) : null}
      <div>
        <Button type="submit" disabled={form.pending}>
          {form.pending ? t("saving") : provider ? t("save") : t("connect")}
        </Button>
      </div>
    </form>
  );
}
