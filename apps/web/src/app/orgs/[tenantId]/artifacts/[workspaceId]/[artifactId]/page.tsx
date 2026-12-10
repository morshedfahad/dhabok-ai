import { previewable } from "@/lib/home";
import type { Metadata } from "next";
import Link from "next/link";
import { getFormatter, getLocale, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { Card } from "@dhabok/ui/card";
import {
  ArtifactSettings,
  EditText,
  UploadArtifact,
} from "@/components/artifacts/artifact-actions";
import { formatBytes } from "@/lib/bytes";
import { apiGet, loadForPage } from "@/lib/server-api";
import type { ArtifactDetail } from "@/lib/types";

export const dynamic = "force-dynamic";

type Params = Promise<{ tenantId: string; workspaceId: string; artifactId: string }>;

export async function generateMetadata({ params }: { params: Params }): Promise<Metadata> {
  const { tenantId, workspaceId, artifactId } = await params;
  const res = await apiGet<ArtifactDetail>(
    `/tenants/${tenantId}/workspaces/${workspaceId}/artifacts/${artifactId}`,
  );
  const t = await getTranslations("artifacts");
  return { title: res.ok ? res.data.artifact.name : t("title") };
}

export default async function ArtifactPage({ params }: { params: Params }) {
  const { tenantId, workspaceId, artifactId } = await params;
  const t = await getTranslations("artifacts");
  const format = await getFormatter();
  const locale = await getLocale();
  const api = `/tenants/${tenantId}/workspaces/${workspaceId}/artifacts/${artifactId}`;
  const here = `/orgs/${tenantId}/artifacts/${workspaceId}/${artifactId}`;
  const res = await loadForPage<ArtifactDetail>(api, here);
  if (!res.ok) return <Alert tone="danger">{t("unavailable")}</Alert>;
  const d = res.data;
  const a = d.artifact;
  const fileUrl = (v: number) => `/api/v1${api}/versions/${v}/file`;

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-col gap-2">
        <Link
          href={`/orgs/${tenantId}/artifacts`}
          className="text-primary w-fit text-sm underline-offset-4 hover:underline"
        >
          {t("back")}
        </Link>
        <h1 className="text-xl font-semibold break-words">{a.name}</h1>
        <p className="text-text-muted text-sm break-words">
          {[
            a.category,
            t("versionShort", { version: a.current_version }),
            formatBytes(a.size_bytes, locale),
            a.status === "archived" ? t("archived") : null,
          ]
            .filter(Boolean)
            .join(" · ")}
        </p>
        {a.objective_id || a.agent_id ? (
          <p className="text-sm">
            {a.objective_id ? (
              <Link
                href={`/orgs/${tenantId}/objectives/${workspaceId}/${a.objective_id}`}
                className="text-primary underline-offset-4 hover:underline"
              >
                {t("fromGoal")}
              </Link>
            ) : null}
            {a.objective_id && a.agent_id ? " · " : null}
            {a.agent_id ? (
              <Link
                href={`/orgs/${tenantId}/agents/${workspaceId}/${a.agent_id}`}
                className="text-primary underline-offset-4 hover:underline"
              >
                {t("byAgent", { name: a.agent_name ?? t("anAgent") })}
              </Link>
            ) : null}
          </p>
        ) : null}
      </div>

      <section aria-labelledby="content-title" className="flex max-w-3xl flex-col gap-3">
        <h2 id="content-title" className="text-lg font-semibold">
          {t("content")}
        </h2>
        {a.is_text && d.text !== null ? (
          d.can_manage ? (
            <EditText tenantId={tenantId} workspaceId={workspaceId} detail={d} />
          ) : (
            <Card>
              <p className="text-sm break-words whitespace-pre-wrap">{d.text}</p>
            </Card>
          )
        ) : (
          <p className="flex flex-col gap-3 text-sm">
            {previewable(a.media_type) ? (
              // eslint-disable-next-line @next/next/no-img-element -- a private file served by the API
              <img
                src={fileUrl(a.current_version)}
                alt={t("previewOf", { name: a.name })}
                className="rounded-ui border-border max-h-[32rem] w-auto max-w-full border object-contain"
              />
            ) : null}
            <a
              href={fileUrl(a.current_version)}
              className="text-primary underline-offset-4 hover:underline"
            >
              {t("download")}
            </a>
          </p>
        )}
        {d.can_manage ? (
          <UploadArtifact
            tenantId={tenantId}
            workspaceId={workspaceId}
            artifactId={a.id}
            maxMb={d.max_file_mb}
          />
        ) : null}
      </section>

      <section aria-labelledby="versions-title" className="flex max-w-3xl flex-col gap-3">
        <h2 id="versions-title" className="text-lg font-semibold">
          {t("versions")}
        </h2>
        <ol className="flex flex-col gap-2">
          {d.versions.map((v) => (
            <li key={v.version}>
              <Card className="flex flex-col gap-1">
                <div className="flex flex-wrap items-baseline justify-between gap-2">
                  <p className="font-medium">
                    {t("version", { version: v.version })}
                    {v.version === a.current_version ? ` · ${t("current")}` : ""}
                  </p>
                  <a
                    href={fileUrl(v.version)}
                    className="text-primary text-sm underline-offset-4 hover:underline"
                  >
                    {t("download")}
                  </a>
                </div>
                <p className="text-text-muted text-sm break-words">
                  {[
                    v.by_agent ? t("madeByAgent") : (v.created_by_name ?? t("formerMember")),
                    format.dateTime(new Date(v.created_at), {
                      dateStyle: "medium",
                      timeStyle: "short",
                    }),
                    formatBytes(v.size_bytes, locale),
                    v.file_name,
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                </p>
                {v.note ? <p className="text-sm break-words">{v.note}</p> : null}
              </Card>
            </li>
          ))}
        </ol>
      </section>

      {d.can_manage ? (
        <section aria-labelledby="settings-title" className="flex max-w-3xl flex-col gap-3">
          <h2 id="settings-title" className="text-lg font-semibold">
            {t("settings")}
          </h2>
          <ArtifactSettings tenantId={tenantId} workspaceId={workspaceId} detail={d} />
        </section>
      ) : null}
    </div>
  );
}
