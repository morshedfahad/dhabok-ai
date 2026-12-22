"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { SelectField, TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { formString, useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { adminFieldCodes } from "@/lib/field-codes";
import type { ModelView, ProviderView } from "@/lib/types";

/** Voices of Azure OpenAI's speaking models. */
const VOICES = [
  "alloy",
  "ash",
  "ballad",
  "coral",
  "echo",
  "fable",
  "nova",
  "onyx",
  "sage",
  "shimmer",
  "verse",
] as const;

/** Voices of Azure OpenAI's realtime (live voice) models. */
const LIVE_VOICES = [
  "alloy",
  "ash",
  "ballad",
  "cedar",
  "coral",
  "echo",
  "marin",
  "sage",
  "shimmer",
  "verse",
] as const;

/** Add a provider's deployment as a model, or change a model's settings. */
/** The model kinds each provider kind serves (as the API checks). */
export function providerFits(provider: ProviderView["kind"], model: string): boolean {
  switch (provider) {
    case "azure_openai":
      return true;
    case "azure_speech":
      return model === "speech_to_text" || model === "text_to_speech";
    case "openai":
      return model === "chat" || model === "embedding";
    case "anthropic":
      return model === "chat";
  }
}

export function ModelForm({
  model,
  providers,
  models = [],
}: {
  model?: ModelView;
  providers: ProviderView[];
  /** Every model, for choosing a fallback. */
  models?: ModelView[];
}) {
  const t = useTranslations("ai");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const [saved, setSaved] = useState(false);
  const [kind, setKind] = useState(model?.kind ?? "chat");
  const embedding = kind === "embedding";
  const listening = kind === "speech_to_text";
  const speaking = kind === "text_to_speech";
  const picture = kind === "image";
  const live = kind === "realtime";
  const speech = listening || speaking;
  // Only chat models write replies: output price, length and fallback.
  const chat = !embedding && !speech && !picture && !live;
  const p = model ? `model-${model.id}` : "model-new";
  const fallbacks = models.filter((m) => m.kind === "chat" && m.id !== model?.id);
  const fitting = providers.filter((pr) => providerFits(pr.kind, kind));
  const [providerId, setProviderId] = useState(model?.provider_id ?? fitting[0]?.id ?? "");
  const providerKind =
    providers.find((pr) => pr.id === (model?.provider_id ?? providerId))?.kind ??
    fitting[0]?.kind ??
    "azure_openai";
  const openAi = providerKind === "azure_openai";
  const defaults =
    speaking && openAi
      ? { deployment: "gpt-4o-mini-tts", name: "Speaking (GPT-4o mini TTS)", price: "16" }
      : listening && openAi
        ? { deployment: "gpt-4o-mini-transcribe", name: "Listening (GPT-4o mini)", price: "50" }
        : speaking
          ? { deployment: "bn-BD-NabanitaNeural", name: "Bangla voice", price: "16" }
          : listening
            ? { deployment: "bn-IN", name: "Bangla listening", price: "277.78" }
            : picture
              ? { deployment: "gpt-image-1", name: "Pictures (GPT Image 1)", price: "40" }
              : live
                ? { deployment: "gpt-realtime", name: "Live voice (GPT Realtime)", price: "4" }
                : embedding
                  ? {
                      deployment: "text-embedding-3-small",
                      name: "Text embedding 3 small",
                      price: "0.02",
                    }
                  : { deployment: "gpt-5-mini", name: "GPT-5 mini", price: "0.25" };

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const element = event.currentTarget;
    const data = new FormData(element);
    const body = {
      name: formString(data, `${p}-name`),
      enabled: data.get(`${p}-enabled`) === "on",
      is_default: data.get(`${p}-default`) === "on",
      input_price: formString(data, `${p}-input`),
      // Embedding and speech models only have one price.
      output_price: chat || live ? formString(data, `${p}-output`) : "0",
      max_output_tokens: chat
        ? Number(formString(data, `${p}-max`)) || 0
        : (model?.max_output_tokens ?? 4000),
      sort_order: Number(formString(data, `${p}-sort`)) || 0,
      fallback_model_id: chat ? formString(data, `${p}-fallback`) || null : null,
      voice: (speaking && openAi) || live ? formString(data, `${p}-voice`) || null : null,
      audio_input_price: live ? formString(data, `${p}-audio-input`) : null,
      audio_output_price: live ? formString(data, `${p}-audio-output`) : null,
    };
    const ok = await form.submit(() =>
      model
        ? apiCall("PUT", `/admin/ai/models/${model.id}`, body)
        : apiCall("POST", "/admin/ai/models", {
            ...body,
            provider_id: formString(data, `${p}-provider`),
            deployment: formString(data, `${p}-deployment`),
            kind,
          }),
    );
    if (ok) {
      setSaved(true);
      if (!model) element.reset();
      router.refresh();
    }
  }

  return (
    <form onSubmit={onSubmit} noValidate className="flex max-w-xl flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      {saved ? <Alert tone="success">{t("saved")}</Alert> : null}
      {model ? null : (
        <>
          <SelectField
            id={`${p}-kind`}
            label={t("kind")}
            hint={t("kindHint")}
            value={kind}
            onChange={(e) => setKind(e.target.value)}
            error={form.fieldError("kind")}
          >
            <option value="chat">{t("kindChat")}</option>
            <option value="embedding">{t("kindEmbedding")}</option>
            <option value="speech_to_text">{t("kindListen")}</option>
            <option value="text_to_speech">{t("kindSpeak")}</option>
            <option value="image">{t("kindImage")}</option>
            <option value="realtime">{t("kindLive")}</option>
          </SelectField>
          <SelectField
            key={`provider-${speech ? "speech" : "openai"}`}
            id={`${p}-provider`}
            label={t("provider")}
            hint={fitting.length === 0 ? t("needOpenAiProvider") : undefined}
            value={providerId}
            onChange={(e) => setProviderId(e.target.value)}
            error={form.fieldError("provider_id")}
          >
            {fitting.map((pr) => (
              <option key={pr.id} value={pr.id}>
                {pr.name}
              </option>
            ))}
          </SelectField>
          <TextField
            key={`deployment-${kind}-${providerKind}`}
            id={`${p}-deployment`}
            label={t("deployment")}
            hint={
              speaking && openAi
                ? t("deploymentHintSpeakOpenAi")
                : listening && openAi
                  ? t("deploymentHintListenOpenAi")
                  : speaking
                    ? t("deploymentHintSpeak")
                    : listening
                      ? t("deploymentHintListen")
                      : picture
                        ? t("deploymentHintImage")
                        : live
                          ? t("deploymentHintLive")
                          : embedding
                            ? t("deploymentHintEmbedding")
                            : t("deploymentHint")
            }
            defaultValue={defaults.deployment}
            autoComplete="off"
            spellCheck={false}
            maxLength={64}
            required
            error={form.fieldError("deployment")}
          />
        </>
      )}
      {speaking && openAi ? (
        <SelectField
          id={`${p}-voice`}
          label={t("voice")}
          hint={t("voiceHint")}
          defaultValue={model?.voice ?? "coral"}
          error={form.fieldError("voice")}
        >
          {VOICES.map((v) => (
            <option key={v} value={v}>
              {v}
            </option>
          ))}
        </SelectField>
      ) : null}
      {live ? (
        <SelectField
          id={`${p}-voice`}
          label={t("voice")}
          hint={t("voiceHintLive")}
          defaultValue={model?.voice ?? "marin"}
          error={form.fieldError("voice")}
        >
          {LIVE_VOICES.map((v) => (
            <option key={v} value={v}>
              {v}
            </option>
          ))}
        </SelectField>
      ) : null}
      <TextField
        key={`name-${kind}-${providerKind}`}
        id={`${p}-name`}
        label={t("modelName")}
        hint={t("modelNameHint")}
        defaultValue={model?.name ?? defaults.name}
        maxLength={80}
        required
        error={form.fieldError("name")}
      />
      <div className="grid gap-4 sm:grid-cols-2">
        <TextField
          key={`input-${kind}-${providerKind}`}
          id={`${p}-input`}
          inputMode="decimal"
          label={
            listening
              ? t("listenPrice")
              : speaking
                ? t("speakPrice")
                : picture
                  ? t("imagePrice")
                  : t("inputPrice")
          }
          hint={
            listening && openAi
              ? t("listenPriceHintOpenAi")
              : listening
                ? t("listenPriceHint")
                : speaking
                  ? t("speakPriceHint")
                  : picture
                    ? t("imagePriceHint")
                    : t("priceHint")
          }
          defaultValue={model?.input_price ?? defaults.price}
          required
          error={form.fieldError("input_price")}
        />
        {!chat && !live ? null : (
          <TextField
            key={`output-${kind}`}
            id={`${p}-output`}
            inputMode="decimal"
            label={t("outputPrice")}
            hint={t("priceHint")}
            defaultValue={model?.output_price ?? (live ? "16" : "2")}
            required
            error={form.fieldError("output_price")}
          />
        )}
        {live ? (
          <>
            <TextField
              id={`${p}-audio-input`}
              inputMode="decimal"
              label={t("audioInputPrice")}
              hint={t("audioPriceHint")}
              defaultValue={model?.audio_input_price ?? "32"}
              required
              error={form.fieldError("audio_input_price")}
            />
            <TextField
              id={`${p}-audio-output`}
              inputMode="decimal"
              label={t("audioOutputPrice")}
              hint={t("audioPriceHint")}
              defaultValue={model?.audio_output_price ?? "64"}
              required
              error={form.fieldError("audio_output_price")}
            />
          </>
        ) : null}
      </div>
      <p className="text-text-muted text-sm">{t("priceNote")}</p>
      <div className="grid gap-4 sm:grid-cols-2">
        {!chat ? null : (
          <TextField
            id={`${p}-max`}
            type="number"
            inputMode="numeric"
            label={t("maxOutput")}
            hint={t("maxOutputHint")}
            defaultValue={model?.max_output_tokens ?? 4000}
            error={form.fieldError("max_output_tokens")}
          />
        )}
        <TextField
          id={`${p}-sort`}
          type="number"
          inputMode="numeric"
          label={t("order")}
          hint={t("orderHint")}
          defaultValue={model?.sort_order ?? 0}
        />
      </div>
      {!chat ? null : (
        <SelectField
          id={`${p}-fallback`}
          label={t("fallback")}
          hint={t("fallbackHint")}
          defaultValue={model?.fallback_model_id ?? ""}
          error={form.fieldError("fallback_model_id")}
        >
          <option value="">{t("fallbackNone")}</option>
          {fallbacks.map((m) => (
            <option key={m.id} value={m.id}>
              {m.name} ({m.deployment})
            </option>
          ))}
        </SelectField>
      )}
      <label className="flex items-start gap-3">
        <input
          type="checkbox"
          name={`${p}-enabled`}
          defaultChecked={model?.enabled ?? true}
          className="mt-1 size-4 accent-[var(--color-primary)]"
        />
        <span className="flex flex-col">
          <span className="font-medium">{t("modelEnabled")}</span>
          <span className="text-text-muted text-sm">{t("modelEnabledHint")}</span>
        </span>
      </label>
      <label className="flex items-start gap-3">
        <input
          type="checkbox"
          name={`${p}-default`}
          defaultChecked={model?.is_default ?? providers.length > 0}
          className="mt-1 size-4 accent-[var(--color-primary)]"
        />
        <span className="flex flex-col">
          <span className="font-medium">{t("isDefault")}</span>
          <span className="text-text-muted text-sm">
            {speech || picture
              ? t("isDefaultHintSpeech")
              : embedding
                ? t("isDefaultHintEmbedding")
                : t("isDefaultHint")}
          </span>
        </span>
      </label>
      {form.fieldError("is_default") ? (
        <p className="text-danger text-sm">{form.fieldError("is_default")}</p>
      ) : null}
      <div>
        <Button type="submit" disabled={form.pending}>
          {form.pending ? t("saving") : model ? t("save") : t("addModel")}
        </Button>
      </div>
    </form>
  );
}
