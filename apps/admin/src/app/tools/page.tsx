import { loose } from "@dhabok/ui/i18n-dynamic";
import { Card, PageHeader } from "@dhabok/ui/card";
import { pickText } from "@dhabok/ui/localized";
import type { Metadata } from "next";
import { getLocale, getTranslations } from "next-intl/server";

import { LoadFailed, NoPermission } from "@/components/list-tools";
import { GoogleClientForm } from "@/components/tools/google-client-form";
import { McpImportForm } from "@/components/tools/mcp-import-form";
import { SocialAppForm } from "@/components/tools/social-app-form";
import { ToolForm } from "@/components/tools/tool-form";
import { ToolSettingsForm } from "@/components/tools/tool-settings-form";
import { can, P } from "@/lib/permissions";
import { apiGet, requireStaff } from "@/lib/server-api";
import type {
  GoogleClientPage,
  LanguageView,
  SocialAppPage,
  ToolSettings,
  ToolView,
} from "@/lib/types";

export async function generateMetadata(): Promise<Metadata> {
  const t = await getTranslations("tools");
  return { title: t("title") };
}

export default async function ToolsPage() {
  const staff = await requireStaff("/tools");
  if (!staff) return <LoadFailed />;
  const t = await getTranslations("tools");
  if (!can(staff, P.aiRead)) {
    return (
      <div className="flex flex-col gap-6">
        <PageHeader title={t("title")} />
        <NoPermission />
      </div>
    );
  }
  const canManage = can(staff, P.aiManage);
  const [tools, settings, google, langs, social] = await Promise.all([
    apiGet<ToolView[]>("/admin/tools"),
    apiGet<ToolSettings>("/admin/tools/settings"),
    apiGet<GoogleClientPage>("/admin/connectors/google"),
    canManage && can(staff, P.settingsRead)
      ? apiGet<LanguageView[]>("/admin/languages")
      : Promise.resolve(null),
    apiGet<SocialAppPage>("/admin/social-apps"),
  ]);
  const meta = social.ok ? social.data.apps.find((a) => a.provider === "meta") : undefined;
  const others = social.ok
    ? (["linkedin", "x", "tiktok"] as const).flatMap((p) => {
        const app = social.data.apps.find((a) => a.provider === p);
        return app ? [{ app, redirect: social.data[`${p}_redirect_uri`] }] : [];
      })
    : [];
  if (!tools.ok || !settings.ok || !google.ok) return <LoadFailed />;
  const locale = await getLocale();
  const languages = langs?.ok ? langs.data : [];
  const editable = canManage && languages.length > 0;

  return (
    <div className="flex flex-col gap-6">
      <PageHeader title={t("title")} intro={t("intro")} />
      <Card className="flex flex-col gap-4">
        <h2 className="text-lg font-semibold">{t("settings")}</h2>
        {settings.data.allowed_domains.length === 0 ? (
          <p className="text-text-muted text-sm">{t("noDomains")}</p>
        ) : null}
        <ToolSettingsForm settings={settings.data} canManage={canManage} />
      </Card>
      <Card className="flex flex-col gap-4">
        <h2 className="text-lg font-semibold">{t("googleTitle")}</h2>
        <p className="text-text-muted text-sm">{t("googleIntro")}</p>
        <GoogleClientForm client={google.data} canManage={canManage} />
        {social.ok ? (
          <div className="flex flex-col gap-1">
            <p className="text-sm font-medium">{t("youtubeTitle")}</p>
            <p className="text-text-muted text-sm">{t("youtubeIntro")}</p>
            <code className="bg-surface-muted rounded-ui p-2 text-sm break-all" dir="ltr">
              {social.data.youtube_redirect_uri}
            </code>
          </div>
        ) : null}
      </Card>
      {social.ok && meta ? (
        <Card className="flex flex-col gap-4">
          <h2 className="text-lg font-semibold">{t("metaTitle")}</h2>
          <p className="text-text-muted text-sm">{t("metaIntro")}</p>
          <SocialAppForm
            app={meta}
            redirectUri={social.data.meta_redirect_uri}
            webhookUrl={social.data.meta_webhook_url}
            verifyToken={social.data.meta_verify_token}
            canManage={canManage}
          />
        </Card>
      ) : null}
      {others.map(({ app, redirect }) => (
        <Card key={app.provider} className="flex flex-col gap-4">
          <h2 className="text-lg font-semibold">{loose(t)(`${app.provider}Title`)}</h2>
          <p className="text-text-muted text-sm">{loose(t)(`${app.provider}Intro`)}</p>
          <SocialAppForm app={app} redirectUri={redirect} canManage={canManage} />
        </Card>
      ))}
      <h2 className="text-lg font-semibold">{t("listTitle")}</h2>
      {tools.data.length === 0 ? (
        <p className="text-text-muted">{t("empty")}</p>
      ) : (
        <ul className="flex flex-col gap-4">
          {tools.data.map((tool) => {
            const name = pickText(tool.name, locale);
            return (
              <li key={tool.id}>
                <Card className="flex flex-col gap-3">
                  <div className="flex flex-wrap items-baseline justify-between gap-2">
                    <h3 className="text-lg font-semibold break-words">{name}</h3>
                    <span
                      className={`rounded-ui px-2 py-0.5 text-sm ${
                        tool.enabled ? "bg-success-bg text-success" : "bg-surface-muted"
                      }`}
                    >
                      {tool.enabled ? t("onBadge") : t("offBadge")}
                    </span>
                  </div>
                  <p className="font-mono text-sm break-all" dir="ltr">
                    {tool.kind === "http" || tool.kind === "mcp"
                      ? `${tool.key} · ${tool.kind === "mcp" ? "MCP" : tool.method} ${tool.url_template}`
                      : tool.key}
                  </p>
                  {tool.kind === "mcp" ? (
                    <p className="text-sm">{t("mcpBadge", { name: tool.mcp_tool ?? "" })}</p>
                  ) : tool.kind === "browser_read" ? (
                    <p className="text-sm">{t("browserBadge")}</p>
                  ) : tool.kind === "browser_act" ? (
                    <p className="text-sm">{t("browserActBadge")}</p>
                  ) : tool.kind !== "http" ? (
                    <p className="text-sm">{t("builtinBadge")}</p>
                  ) : null}
                  {pickText(tool.summary, locale) ? (
                    <p className="text-text-muted text-sm">{pickText(tool.summary, locale)}</p>
                  ) : null}
                  <p className="text-sm">
                    {t("paramCount", { count: tool.parameters.length })}
                    {tool.has_secret
                      ? ` · ${t("hasSecret", { header: tool.secret_header ?? "" })}`
                      : ""}
                  </p>
                  {editable ? (
                    <details>
                      <summary className="text-primary w-fit cursor-pointer text-sm font-medium underline-offset-4 hover:underline">
                        {t("edit", { name })}
                      </summary>
                      <div className="mt-4">
                        <ToolForm tool={tool} languages={languages} />
                      </div>
                    </details>
                  ) : null}
                </Card>
              </li>
            );
          })}
        </ul>
      )}
      {canManage ? (
        <details>
          <summary className="text-primary w-fit cursor-pointer font-medium underline-offset-4 hover:underline">
            {t("mcp.title")}
          </summary>
          <Card className="mt-4 flex flex-col gap-4">
            <p className="text-text-muted text-sm">{t("mcp.intro")}</p>
            <McpImportForm />
          </Card>
        </details>
      ) : null}
      {editable ? (
        <details open={tools.data.length === 0}>
          <summary className="text-primary w-fit cursor-pointer font-medium underline-offset-4 hover:underline">
            {t("addTitle")}
          </summary>
          <Card className="mt-4 flex flex-col gap-4">
            <ToolForm languages={languages} />
          </Card>
        </details>
      ) : null}
    </div>
  );
}
