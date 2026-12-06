"use client";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { SelectField, TextField } from "@dhabok/ui/field";
import { FormAlert } from "@dhabok/ui/form-alert";
import { formString, useApiForm } from "@dhabok/ui/use-api-form";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { adminFieldCodes } from "@/lib/field-codes";
import type { CreditPack } from "@/lib/types";

/** Adds a credit pack, or changes one. Orders already made keep their price. */
export function CreditPackForm({ pack }: { pack?: CreditPack }) {
  const t = useTranslations("payments");
  const router = useRouter();
  const form = useApiForm({ fieldCodes: adminFieldCodes });
  const [saved, setSaved] = useState(false);
  const p = pack ? `pack-${pack.id}` : "pack-new";

  async function onSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setSaved(false);
    const element = event.currentTarget;
    const data = new FormData(element);
    const body = {
      credits: formString(data, `${p}-credits`),
      price: formString(data, `${p}-price`),
      currency: formString(data, `${p}-currency`),
      active: data.get(`${p}-active`) === "on",
      sort_order: Number.parseInt(formString(data, `${p}-order`), 10) || 0,
    };
    const ok = await form.submit(() =>
      pack
        ? apiCall("PUT", `/admin/billing/credit-packs/${pack.id}`, body)
        : apiCall("POST", "/admin/billing/credit-packs", body),
    );
    if (ok) {
      setSaved(true);
      if (!pack) element.reset();
      router.refresh();
    }
  }

  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-3">
      <FormAlert message={form.message} error={form.error} />
      <div className="grid gap-3 sm:grid-cols-4">
        <TextField
          id={`${p}-credits`}
          label={t("packCredits")}
          inputMode="numeric"
          defaultValue={pack?.credits ?? ""}
          required
          error={form.fieldError("credits")}
        />
        <TextField
          id={`${p}-price`}
          label={t("packPrice")}
          inputMode="decimal"
          defaultValue={pack?.price ?? ""}
          required
          error={form.fieldError("price")}
        />
        <SelectField
          id={`${p}-currency`}
          label={t("packCurrency")}
          defaultValue={pack?.currency ?? "BDT"}
          error={form.fieldError("currency")}
        >
          <option value="BDT">BDT</option>
          <option value="USD">USD</option>
        </SelectField>
        <TextField
          id={`${p}-order`}
          label={t("packOrder")}
          inputMode="numeric"
          defaultValue={String(pack?.sort_order ?? 0)}
        />
      </div>
      <div className="flex flex-wrap items-center gap-4">
        <label className="flex items-center gap-2">
          <input
            type="checkbox"
            name={`${p}-active`}
            defaultChecked={pack?.active ?? true}
            className="size-4 accent-[var(--color-primary)]"
          />
          <span>{t("packActive")}</span>
        </label>
        <Button type="submit" size="sm" disabled={form.pending}>
          {form.pending ? t("saving") : pack ? t("save") : t("addPack")}
        </Button>
        {saved ? (
          <span role="status" className="text-success text-sm">
            {t("saved")}
          </span>
        ) : null}
      </div>
    </form>
  );
}
