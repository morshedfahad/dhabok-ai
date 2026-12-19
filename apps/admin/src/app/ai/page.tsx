import { Card, PageHeader } from "@dhabok/ui/card";
import type { Metadata } from "next";
import { getTranslations } from "next-intl/server";

import { ModelForm } from "@/components/ai/model-form";
import { ModelTest } from "@/components/ai/model-test";
import { ProviderForm } from "@/components/ai/provider-form";
import { LoadFailed, NoPermission } from "@/components/list-tools";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type { ModelView, ProviderView } from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("ai");
  return { title: t("title") };
}

function Badge({ tone, children }: { tone: "ok" | "off" | "plain"; children: React.ReactNode }) {
  const cls =
    tone === "ok"
      ? "bg-success-bg text-success"
      : tone === "off"
        ? "bg-danger-bg text-danger"
        : "bg-surface-muted";
  return <span className={`rounded-ui px-2 py-0.5 text-sm ${cls}`}>{children}</span>;
}

export default async function AiPage() {
  const staff = await requireStaff("/ai");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("ai");
  if (!can(staff, P.aiRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }
  const canManage = can(staff, P.aiManage);
  const [providers, models] = await Promise.all([
    apiGet<ProviderView[]>("/admin/ai/providers"),
    apiGet<ModelView[]>("/admin/ai/models"),
  ]);
  if (!providers.ok || !models.ok) return <LoadFailed />;
  const chat = models.data.filter((m) => m.kind === "chat");
  const hasDefault = chat.some((m) => m.is_default && m.enabled && m.provider_enabled);
  const hasEmbedding = models.data.some(
    (m) => m.kind === "embedding" && m.is_default && m.enabled && m.provider_enabled,
  );

  return (
    <div className="flex flex-col gap-8">
      <PageHeader title={t("title")} intro={t("intro")} />

      <section aria-labelledby="providers" className="flex flex-col gap-4">
        <h2 id="providers" className="text-lg font-semibold">
          {t("providers")}
        </h2>
        {providers.data.length === 0 ? (
          <p className="text-text-muted">{t("noProviders")}</p>
        ) : (
          <ul className="flex flex-col gap-4">
            {providers.data.map((pr) => (
              <li key={pr.id}>
                <Card className="flex flex-col gap-3">
                  <div className="flex flex-wrap items-baseline justify-between gap-2">
                    <h3 className="font-semibold">{pr.name}</h3>
                    <span className="flex flex-wrap gap-2">
                      <Badge tone="plain">
                        {pr.kind === "azure_speech" ? t("azureSpeech") : t("azure")}
                      </Badge>
                      <Badge tone={pr.enabled ? "ok" : "off"}>
                        {pr.enabled ? t("on") : t("off")}
                      </Badge>
                    </span>
                  </div>
                  <dl className="grid gap-x-4 gap-y-1 text-sm sm:grid-cols-[max-content_1fr]">
                    <dt className="text-text-muted">{t("endpoint")}</dt>
                    <dd className="font-mono break-all" translate="no">
                      {pr.endpoint}
                    </dd>
                    {pr.kind === "azure_speech" ? null : (
                      <>
                        <dt className="text-text-muted">{t("apiVersion")}</dt>
                        <dd className="font-mono" translate="no">
                          {pr.api_version ?? t("v1")}
                        </dd>
                      </>
                    )}
                    <dt className="text-text-muted">{t("apiKey")}</dt>
                    <dd>{t("keySaved")}</dd>
                    <dt className="text-text-muted">{t("models")}</dt>
                    <dd>{pr.model_count}</dd>
                  </dl>
                  {canManage ? (
                    <details>
                      <summary className="text-primary w-fit cursor-pointer text-sm font-medium underline-offset-4 hover:underline">
                        {t("editProvider", { name: pr.name })}
                      </summary>
                      <div className="mt-4">
                        <ProviderForm provider={pr} />
                      </div>
                    </details>
                  ) : null}
                </Card>
              </li>
            ))}
          </ul>
        )}
        {canManage ? (
          <details open={providers.data.length === 0}>
            <summary className="text-primary w-fit cursor-pointer font-medium underline-offset-4 hover:underline">
              {t("connectTitle")}
            </summary>
            <Card className="mt-4 flex flex-col gap-4">
              <p className="text-text-muted text-sm">{t("connectIntro")}</p>
              <ProviderForm />
            </Card>
          </details>
        ) : null}
      </section>

      <section aria-labelledby="models" className="flex flex-col gap-4">
        <h2 id="models" className="text-lg font-semibold">
          {t("models")}
        </h2>
        <p className="text-text-muted max-w-prose">{t("modelsIntro")}</p>
        {chat.length > 0 && !hasDefault ? (
          <p className="text-danger text-sm">{t("noDefault")}</p>
        ) : null}
        {models.data.length > 0 && !hasEmbedding ? (
          <p className="text-text-muted text-sm">{t("noEmbedding")}</p>
        ) : null}
        {models.data.length === 0 ? (
          <p className="text-text-muted">{t("noModels")}</p>
        ) : (
          <ul className="flex flex-col gap-4">
            {models.data.map((m) => (
              <li key={m.id}>
                <Card className="flex flex-col gap-3">
                  <div className="flex flex-wrap items-baseline justify-between gap-2">
                    <h3 className="font-semibold">{m.name}</h3>
                    <span className="flex flex-wrap gap-2">
                      {m.kind === "embedding" ? (
                        <Badge tone="plain">{t("embeddingBadge")}</Badge>
                      ) : m.kind === "speech_to_text" ? (
                        <Badge tone="plain">{t("kindListen")}</Badge>
                      ) : m.kind === "text_to_speech" ? (
                        <Badge tone="plain">
                          {m.voice ? `${t("kindSpeak")} · ${m.voice}` : t("kindSpeak")}
                        </Badge>
                      ) : m.kind === "image" ? (
                        <Badge tone="plain">{t("kindImage")}</Badge>
                      ) : m.kind === "realtime" ? (
                        <Badge tone="plain">
                          {m.voice ? `${t("kindLive")} · ${m.voice}` : t("kindLive")}
                        </Badge>
                      ) : null}
                      {m.is_default ? <Badge tone="plain">{t("defaultBadge")}</Badge> : null}
                      <Badge tone={m.enabled && m.provider_enabled ? "ok" : "off"}>
                        {!m.provider_enabled ? t("providerOff") : m.enabled ? t("on") : t("off")}
                      </Badge>
                    </span>
                  </div>
                  <dl className="grid gap-x-4 gap-y-1 text-sm sm:grid-cols-[max-content_1fr]">
                    <dt className="text-text-muted">{t("deployment")}</dt>
                    <dd className="font-mono" translate="no">
                      {m.deployment} · {m.provider_name}
                    </dd>
                    <dt className="text-text-muted">{t("prices")}</dt>
                    <dd>
                      {m.kind === "embedding"
                        ? t("priceLineEmbedding", { input: m.input_price })
                        : m.kind === "speech_to_text"
                          ? t("priceLineListen", { input: m.input_price })
                          : m.kind === "text_to_speech"
                            ? t("priceLineSpeak", { input: m.input_price })
                            : m.kind === "image"
                              ? t("priceLineImage", { input: m.input_price })
                              : m.kind === "realtime"
                                ? t("priceLineLive", {
                                    input: m.input_price,
                                    output: m.output_price,
                                    audioIn: m.audio_input_price ?? "0",
                                    audioOut: m.audio_output_price ?? "0",
                                  })
                                : t("priceLine", { input: m.input_price, output: m.output_price })}
                    </dd>
                    {m.kind !== "chat" ? null : (
                      <>
                        <dt className="text-text-muted">{t("maxOutput")}</dt>
                        <dd>{m.max_output_tokens}</dd>
                      </>
                    )}
                    <dt className="text-text-muted">{t("usage30")}</dt>
                    <dd>
                      {t("usageLine", {
                        calls: m.usage.calls,
                        errors: m.usage.errors,
                        tokens: m.usage.input_tokens + m.usage.output_tokens,
                        cost: m.usage.cost_usd,
                      })}
                    </dd>
                  </dl>
                  {canManage ? (
                    <>
                      <ModelTest modelId={m.id} name={m.name} />
                      <details>
                        <summary className="text-primary w-fit cursor-pointer text-sm font-medium underline-offset-4 hover:underline">
                          {t("editModel", { name: m.name })}
                        </summary>
                        <div className="mt-4">
                          <ModelForm model={m} providers={providers.data} models={models.data} />
                        </div>
                      </details>
                    </>
                  ) : null}
                </Card>
              </li>
            ))}
          </ul>
        )}
        {canManage && providers.data.length > 0 ? (
          <details open={models.data.length === 0}>
            <summary className="text-primary w-fit cursor-pointer font-medium underline-offset-4 hover:underline">
              {t("addModelTitle")}
            </summary>
            <Card className="mt-4 flex flex-col gap-4">
              <p className="text-text-muted text-sm">{t("addModelIntro")}</p>
              <ModelForm providers={providers.data} models={models.data} />
            </Card>
          </details>
        ) : null}
      </section>
      <p className="text-text-muted text-sm">{t("note")}</p>
    </div>
  );
}
