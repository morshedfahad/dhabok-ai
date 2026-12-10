"use client";

import { Alert } from "@dhabok/ui/alert";
import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { ArrowDown, ArrowUp, Trash2 } from "lucide-react";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useRef, useState } from "react";

import { LocalizedFields, readLocalized } from "@/components/modules/localized-fields";
import { adminFieldCodes } from "@/lib/field-codes";
import type { FaqItem, HelpSettings, LanguageView } from "@/lib/types";

export const FAQ_MAX = 40;

interface Row {
  key: number;
  item: FaqItem;
}

/** Moves row `i` by `by` places; out-of-range moves change nothing. */
export function move<T>(rows: readonly T[], i: number, by: number): T[] {
  const j = i + by;
  if (i < 0 || i >= rows.length || j < 0 || j >= rows.length) return [...rows];
  const out = [...rows];
  const [r] = out.splice(i, 1);
  if (r !== undefined) out.splice(j, 0, r);
  return out;
}

/** Edits the customer help page: questions, support chat box, contact address. */
export function HelpForm({
  settings,
  languages,
  canManage,
}: {
  settings: HelpSettings;
  languages: LanguageView[];
  canManage: boolean;
}) {
  const t = useTranslations("help");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const next = useRef(settings.faq.length);
  const [rows, setRows] = useState<Row[]>(() => settings.faq.map((item, key) => ({ key, item })));
  const [saved, setSaved] = useState(false);

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const data = new FormData(event.currentTarget);
    const faq = rows.map((r) => ({
      question: readLocalized(data, `q${r.key}`, languages),
      answer: readLocalized(data, `a${r.key}`, languages),
    }));
    const text = (name: string) => {
      const v = data.get(name);
      return typeof v === "string" && v.trim() ? v.trim() : null;
    };
    const ok = await form.submit(() =>
      apiCall<HelpSettings>("PUT", "/admin/help", {
        faq,
        chat_key: text("chat_key"),
        contact_email: text("contact_email"),
      }),
    );
    if (ok) {
      setSaved(true);
      router.refresh();
    }
  }

  function add() {
    setRows((r) => [...r, { key: next.current++, item: { question: {}, answer: {} } }]);
  }

  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-6">
      <FormAlert message={form.message} error={form.error} />
      {saved ? <Alert tone="success">{t("saved")}</Alert> : null}
      <fieldset disabled={!canManage} className="flex flex-col gap-6">
        <legend className="sr-only">{t("title")}</legend>
        <div className="grid gap-4 sm:grid-cols-2">
          <TextField
            id="chat_key"
            name="chat_key"
            label={t("chatKey")}
            hint={t("chatKeyHint")}
            defaultValue={settings.chat_key ?? ""}
            maxLength={64}
            error={form.fieldError("chat_key")}
          />
          <TextField
            id="contact_email"
            name="contact_email"
            type="email"
            label={t("contactEmail")}
            hint={t("contactEmailHint")}
            defaultValue={settings.contact_email ?? ""}
            maxLength={254}
            error={form.fieldError("contact_email")}
          />
        </div>

        <div className="flex flex-col gap-3">
          <h2 className="text-lg font-semibold">{t("questions")}</h2>
          {form.fieldError("faq") ? <Alert tone="danger">{form.fieldError("faq")}</Alert> : null}
          {rows.length === 0 ? <p className="text-text-muted">{t("noQuestions")}</p> : null}
          <ol className="flex flex-col gap-4">
            {rows.map((r, i) => (
              <li key={r.key} className="rounded-ui border-border flex flex-col gap-3 border p-4">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-text-muted text-sm">{t("number", { n: i + 1 })}</span>
                  <div className="flex gap-1">
                    <Button
                      variant="ghost"
                      size="icon"
                      aria-label={t("up")}
                      disabled={i === 0}
                      onClick={() => setRows((x) => move(x, i, -1))}
                    >
                      <ArrowUp aria-hidden="true" className="size-4" />
                    </Button>
                    <Button
                      variant="ghost"
                      size="icon"
                      aria-label={t("down")}
                      disabled={i === rows.length - 1}
                      onClick={() => setRows((x) => move(x, i, 1))}
                    >
                      <ArrowDown aria-hidden="true" className="size-4" />
                    </Button>
                    <Button
                      variant="ghost"
                      size="icon"
                      aria-label={t("remove")}
                      onClick={() => setRows((x) => x.filter((y) => y.key !== r.key))}
                    >
                      <Trash2 aria-hidden="true" className="size-4" />
                    </Button>
                  </div>
                </div>
                <LocalizedFields
                  prefix={`q${r.key}`}
                  label={t("question")}
                  languages={languages}
                  value={r.item.question}
                  required
                  maxLength={200}
                />
                <LocalizedFields
                  prefix={`a${r.key}`}
                  label={t("answer")}
                  languages={languages}
                  value={r.item.answer}
                  required
                  multiline
                  maxLength={2000}
                />
              </li>
            ))}
          </ol>
          <div>
            <Button variant="outline" onClick={add} disabled={rows.length >= FAQ_MAX}>
              {t("add")}
            </Button>
          </div>
        </div>
      </fieldset>
      {canManage ? (
        <div>
          <Button type="submit" disabled={form.pending}>
            {t("save")}
          </Button>
        </div>
      ) : null}
    </form>
  );
}
