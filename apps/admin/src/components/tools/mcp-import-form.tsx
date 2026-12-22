"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { TextField } from "@dhabok/ui/field";
import { loose } from "@dhabok/ui/i18n-dynamic";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useId, useState } from "react";

import type { McpFound } from "@/lib/types";

/** Why reading a server failed (`tools.mcp.errors.*`). */
export const MCP_ERRORS = [
  "domain_not_allowed",
  "credentials_rejected",
  "unreachable",
  "blocked_address",
  "invalid_address",
  "timeout",
  "too_large",
  "bad_response",
  "server_error",
  "http_error",
] as const;

/** The message key for an error from the API. */
export function mcpError(error: { code: string; details?: unknown }): string {
  const fields = (error.details as { fields?: { field?: string; code?: string }[] } | null)?.fields;
  const f = fields?.[0];
  if (f?.field === "url" && (MCP_ERRORS as readonly string[]).includes(f.code ?? "")) {
    return f.code as string;
  }
  if (f?.field === "url") return "badUrl";
  if (f?.field === "secret_header" || f?.field === "secret_value") return "badSecret";
  if (f?.field === "prefix") return "badPrefix";
  return "other";
}

/** Reads the tools of an MCP server and adds the chosen ones, switched off. */
export function McpImportForm() {
  const t = useTranslations("tools.mcp");
  const router = useRouter();
  const id = useId();
  const [url, setUrl] = useState("");
  const [header, setHeader] = useState("Authorization");
  const [secret, setSecret] = useState("");
  const [prefix, setPrefix] = useState("");
  const [found, setFound] = useState<McpFound[] | null>(null);
  const [chosen, setChosen] = useState<string[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<string | null>(null);

  const server = () => ({
    url: url.trim(),
    secret_header: secret.trim() ? header.trim() : null,
    secret_value: secret.trim() || null,
    prefix: prefix.trim(),
  });

  async function discover(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    setBusy(true);
    setError(null);
    setDone(null);
    const res = await apiCall<McpFound[]>("POST", "/admin/tools/mcp/discover", server());
    setBusy(false);
    if (!res.ok) {
      setFound(null);
      setError(loose(t)(`errors.${mcpError(res.error)}`));
      return;
    }
    setFound(res.data);
    setChosen([]);
  }

  async function add() {
    setBusy(true);
    setError(null);
    const res = await apiCall<{ added: string[]; skipped: string[] }>(
      "POST",
      "/admin/tools/mcp/import",
      { ...server(), tools: chosen },
    );
    setBusy(false);
    if (!res.ok) {
      setError(loose(t)(`errors.${mcpError(res.error)}`));
      return;
    }
    setDone(t("added", { count: res.data.added.length }));
    setFound(null);
    setChosen([]);
    router.refresh();
  }

  return (
    <div className="flex flex-col gap-4">
      <form onSubmit={(e) => void discover(e)} noValidate className="flex flex-col gap-4">
        {error ? <Alert tone="danger">{error}</Alert> : null}
        {done ? <Alert tone="success">{done}</Alert> : null}
        <TextField
          id={`${id}-url`}
          label={t("url")}
          hint={t("urlHint")}
          dir="ltr"
          inputMode="url"
          value={url}
          onChange={(e) => setUrl(e.target.value)}
        />
        <div className="grid gap-4 sm:grid-cols-2">
          <TextField
            id={`${id}-header`}
            label={t("header")}
            hint={t("headerHint")}
            dir="ltr"
            value={header}
            onChange={(e) => setHeader(e.target.value)}
          />
          <TextField
            id={`${id}-secret`}
            label={t("secret")}
            hint={t("secretHint")}
            type="password"
            autoComplete="new-password"
            dir="ltr"
            value={secret}
            onChange={(e) => setSecret(e.target.value)}
          />
        </div>
        <TextField
          id={`${id}-prefix`}
          label={t("prefix")}
          hint={t("prefixHint")}
          dir="ltr"
          maxLength={20}
          value={prefix}
          onChange={(e) => setPrefix(e.target.value)}
        />
        <div>
          <Button type="submit" variant="outline" disabled={busy || !url.trim()}>
            {busy && !found ? t("reading") : t("discover")}
          </Button>
        </div>
      </form>
      {found ? (
        found.length === 0 ? (
          <p className="text-text-muted text-sm">{t("none")}</p>
        ) : (
          <fieldset className="flex flex-col gap-3">
            <legend className="mb-1 text-sm font-medium">{t("choose")}</legend>
            {found.map((f) => (
              <label
                key={f.name}
                className="border-border rounded-ui flex min-h-11 cursor-pointer items-start gap-3 border p-3 text-sm"
              >
                <input
                  type="checkbox"
                  className="accent-primary mt-0.5 size-5 shrink-0"
                  disabled={f.added}
                  checked={f.added || chosen.includes(f.name)}
                  onChange={(e) =>
                    setChosen((c) =>
                      e.target.checked ? [...c, f.name] : c.filter((n) => n !== f.name),
                    )
                  }
                />
                <span className="flex min-w-0 flex-col gap-0.5">
                  <span className="font-medium break-words">
                    {f.name}
                    <span className="text-text-muted font-mono font-normal" dir="ltr">
                      {" "}
                      · {f.key}
                    </span>
                  </span>
                  {f.description ? <span className="text-text-muted">{f.description}</span> : null}
                  {f.added ? <span className="text-success">{t("alreadyAdded")}</span> : null}
                </span>
              </label>
            ))}
            <div>
              <Button
                type="button"
                disabled={busy || chosen.length === 0}
                onClick={() => void add()}
              >
                {busy ? t("adding") : t("add", { count: chosen.length })}
              </Button>
            </div>
          </fieldset>
        )
      ) : null}
    </div>
  );
}
