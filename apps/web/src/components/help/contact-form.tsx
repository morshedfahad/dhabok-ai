"use client";

import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { SelectField, TextAreaField, TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { webFieldCodes } from "@/lib/field-codes";

export const TOPICS = ["account", "billing", "agents", "bug", "feedback", "other"] as const;

/** Sends a message to the Dhabok team. */
export function ContactForm({
  name: initialName,
  email: initialEmail,
  topic: initialTopic = "other",
}: {
  name: string;
  email: string;
  topic?: string;
}) {
  const t = useTranslations("help");
  const form = useApiForm({ fieldCodes: webFieldCodes });
  const [name, setName] = useState(initialName);
  const [email, setEmail] = useState(initialEmail);
  const [topic, setTopic] = useState<string>(
    (TOPICS as readonly string[]).includes(initialTopic) ? initialTopic : "other",
  );
  const [message, setMessage] = useState("");
  const [sent, setSent] = useState(false);

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const res = await form.submit(() =>
      apiCall("POST", "/help/contact", { name, email, topic, message }),
    );
    if (res) {
      setMessage("");
      setSent(true);
    }
  }

  if (sent) {
    return (
      <div role="status" className="rounded-ui border-border bg-success-bg text-success border p-4">
        <p className="font-medium">{t("sent")}</p>
        <button
          type="button"
          className="mt-2 text-sm underline underline-offset-4"
          onClick={() => setSent(false)}
        >
          {t("sendAnother")}
        </button>
      </div>
    );
  }

  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-4">
      <FormAlert message={form.message} error={form.error} />
      <div className="grid gap-4 sm:grid-cols-2">
        <TextField
          id="contact-name"
          label={t("name")}
          autoComplete="name"
          maxLength={100}
          required
          value={name}
          onChange={(e) => setName(e.target.value)}
          error={form.fieldError("name")}
        />
        <TextField
          id="contact-email"
          label={t("email")}
          type="email"
          autoComplete="email"
          required
          value={email}
          onChange={(e) => setEmail(e.target.value)}
          error={form.fieldError("email")}
        />
      </div>
      <SelectField
        id="contact-topic"
        label={t("topic")}
        value={topic}
        onChange={(e) => setTopic(e.target.value)}
        error={form.fieldError("topic")}
      >
        {TOPICS.map((k) => (
          <option key={k} value={k}>
            {t(`topics.${k}`)}
          </option>
        ))}
      </SelectField>
      <TextAreaField
        id="contact-message"
        label={t("message")}
        hint={t("messageHint")}
        rows={5}
        maxLength={8000}
        required
        value={message}
        onChange={(e) => setMessage(e.target.value)}
        error={form.fieldError("message")}
      />
      <div>
        <Button type="submit" disabled={form.pending}>
          {t("send")}
        </Button>
      </div>
    </form>
  );
}
