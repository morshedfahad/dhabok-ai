"use client";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { SelectField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import type { FormEvent } from "react";

/** Pick a bundle or module and give it to the organization. */
export function GrantForm({
  id,
  label,
  button,
  pathFor,
  options,
}: {
  id: string;
  label: string;
  button: string;
  /** API path for the chosen value. */
  pathFor: string;
  options: { value: string; label: string }[];
}) {
  const router = useRouter();
  const form = useApiForm();

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const value = new FormData(event.currentTarget).get(id);
    if (typeof value !== "string" || !value) return;
    const ok = await form.submit(() =>
      apiCall("PUT", pathFor.replace("{value}", encodeURIComponent(value))),
    );
    if (ok) router.refresh();
  }

  return (
    <form onSubmit={onSubmit} className="flex flex-col gap-3">
      <FormAlert message={form.message} error={form.error} />
      <div className="flex flex-wrap items-end gap-3">
        <div className="min-w-56 flex-1">
          <SelectField id={id} label={label}>
            {options.map((o) => (
              <option key={o.value} value={o.value}>
                {o.label}
              </option>
            ))}
          </SelectField>
        </div>
        <Button type="submit" disabled={form.pending}>
          {button}
        </Button>
      </div>
    </form>
  );
}
