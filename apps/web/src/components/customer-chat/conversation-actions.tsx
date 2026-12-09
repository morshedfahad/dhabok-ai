"use client";

import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { TextAreaField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { webFieldCodes } from "@/lib/field-codes";
import type { VisitorConversation } from "@/lib/types";

type Action = "take_over" | "hand_back" | "solve" | "reopen";

/** Which buttons a conversation offers. */
export function actionsFor(c: Pick<VisitorConversation, "mine" | "item">): Action[] {
  if (c.item.status === "solved") return ["reopen"];
  const out: Action[] = [];
  if (!c.mine) out.push("take_over");
  if (c.item.taken_over_by_name || c.item.status === "needs_person") out.push("hand_back");
  out.push("solve");
  return out;
}

/** Answer a visitor, take over, hand back to the team member, or solve. */
export function ConversationActions({
  tenantId,
  workspaceId,
  conversation,
}: {
  tenantId: string;
  workspaceId: string;
  conversation: VisitorConversation;
}) {
  const t = useTranslations("customerChat");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: webFieldCodes });
  const [body, setBody] = useState("");
  const base = `/tenants/${tenantId}/workspaces/${workspaceId}/visitor-conversations/${conversation.item.id}`;

  async function reply(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const res = await form.submit(() => apiCall("POST", `${base}/reply`, { body }));
    if (res) {
      setBody("");
      router.refresh();
    }
  }

  async function act(action: Action) {
    const res = await form.submit(() => apiCall("POST", `${base}/${action}`));
    if (res) router.refresh();
  }

  return (
    <div className="flex flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      <form onSubmit={reply} noValidate className="flex flex-col gap-2">
        <TextAreaField
          id={`reply-${conversation.item.id}`}
          label={t("reply")}
          hint={t("replyHint")}
          rows={3}
          maxLength={4000}
          value={body}
          onChange={(e) => setBody(e.target.value)}
          error={form.fieldError("body")}
        />
        <div>
          <Button type="submit" disabled={form.pending || body.trim() === ""}>
            {t("send")}
          </Button>
        </div>
      </form>
      <div className="flex flex-wrap gap-2">
        {actionsFor(conversation).map((a) => (
          <Button key={a} variant="outline" onClick={() => act(a)} disabled={form.pending}>
            {t(`action.${a}`)}
          </Button>
        ))}
      </div>
    </div>
  );
}
