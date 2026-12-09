"use client";

import { useRouter } from "next/navigation";
import { useFormatter, useTranslations } from "next-intl";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import type { MemoryList } from "@/lib/types";

/** An agent's notes from earlier tasks, with ways to remove them. */
export function AgentMemory({
  tenantId,
  workspaceId,
  agentId,
  list,
}: {
  tenantId: string;
  workspaceId: string;
  agentId: string;
  list: MemoryList;
}) {
  const t = useTranslations("memory");
  const format = useFormatter();
  const router = useRouter();
  const form = useApiForm();
  const base = `/tenants/${tenantId}/workspaces/${workspaceId}/agents/${agentId}/memories`;

  async function forget(id: string | null) {
    if (id === null && !window.confirm(t("forgetAllConfirm"))) return;
    const res = await form.submit(() => apiCall("DELETE", id ? `${base}/${id}` : base));
    if (res) router.refresh();
  }

  return (
    <div className="flex flex-col gap-3">
      <p className="text-text-muted max-w-prose text-sm">
        {t("intro", { max: list.max_per_agent })}
      </p>
      <FormAlert message={form.message} error={form.error} />
      {list.memories.length === 0 ? (
        <p className="text-text-muted text-sm">{t("empty")}</p>
      ) : (
        <>
          <ul className="flex flex-col gap-2">
            {list.memories.map((m) => (
              <li
                key={m.id}
                className="border-border flex flex-col gap-2 rounded-md border p-3 sm:flex-row sm:items-start sm:justify-between"
              >
                <div className="flex flex-col gap-1">
                  <p className="text-sm break-words whitespace-pre-wrap">{m.content}</p>
                  <p className="text-text-muted text-xs">
                    {format.dateTime(new Date(m.created_at), {
                      dateStyle: "medium",
                      timeStyle: "short",
                    })}
                  </p>
                </div>
                <Button
                  variant="outline"
                  size="sm"
                  onClick={() => forget(m.id)}
                  disabled={form.pending}
                >
                  {t("forget")}
                </Button>
              </li>
            ))}
          </ul>
          <div>
            <Button variant="outline" onClick={() => forget(null)} disabled={form.pending}>
              {t("forgetAll")}
            </Button>
          </div>
        </>
      )}
    </div>
  );
}
