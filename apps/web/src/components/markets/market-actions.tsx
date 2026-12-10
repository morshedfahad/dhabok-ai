"use client";

import { Sparkles } from "lucide-react";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { FormAlert } from "@dhabok/ui/form-alert";
import { useApiForm } from "@dhabok/ui/use-api-form";
import { webFieldCodes } from "@/lib/field-codes";
import { researchGoal } from "@/lib/markets";
import type { ObjectiveDetail, SymbolView } from "@/lib/types";

const CONFLICTS = [
  "watchlist_full",
  "alerts_full",
  "not_enough_cash",
  "not_enough_shares",
  "market_not_set_up",
] as const;

/** A known conflict reason in `details`, or null. */
export function marketConflict(details: unknown): (typeof CONFLICTS)[number] | null {
  const reason = (details as { reason?: string } | null | undefined)?.reason;
  return CONFLICTS.find((c) => c === reason) ?? null;
}

function useMarketForm() {
  const t = useTranslations("markets");
  const form = useApiForm({ fieldCodes: webFieldCodes });
  const conflict = form.error?.code === "conflict" ? marketConflict(form.error.details) : null;
  const message = conflict
    ? t(`conflict.${conflict}`)
    : form.error?.code === "service_unavailable"
      ? t("sourceDown")
      : form.message;
  return { form, message };
}

const input =
  "rounded-ui border-border bg-surface focus-visible:outline-primary min-h-11 border px-3 text-base";

/** Add a symbol to the watchlist. */
export function WatchForm({ tenantId, market }: { tenantId: string; market: string }) {
  const t = useTranslations("markets");
  const router = useRouter();
  const { form, message } = useMarketForm();
  const [symbol, setSymbol] = useState("");

  async function onSubmit(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    const res = await form.submit(() =>
      apiCall("POST", `/tenants/${tenantId}/markets/${market}/watchlist`, { symbol }),
    );
    if (res) {
      setSymbol("");
      router.refresh();
    }
  }

  const error = form.fieldError("symbol");
  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-2">
      <FormAlert message={error ? null : message} error={form.error} />
      <label htmlFor={`watch-${market}`} className="text-sm font-medium">
        {t("addSymbol")}
      </label>
      <div className="flex flex-wrap gap-2">
        <input
          id={`watch-${market}`}
          value={symbol}
          onChange={(e) => setSymbol(e.target.value)}
          placeholder={market === "us" ? "AAPL" : "GP"}
          maxLength={20}
          autoComplete="off"
          spellCheck={false}
          aria-invalid={error ? true : undefined}
          aria-describedby={error ? `watch-${market}-error` : undefined}
          className={`${input} w-40 uppercase`}
        />
        <Button type="submit" disabled={form.pending || symbol.trim() === ""}>
          {form.pending ? t("adding") : t("add")}
        </Button>
      </div>
      {error ? (
        <p id={`watch-${market}-error`} className="text-danger text-sm">
          {error}
        </p>
      ) : null}
    </form>
  );
}

/** A small button that calls the API and refreshes the page. */
export function MarketButton({
  method,
  path,
  label,
  confirm,
}: {
  method: "POST" | "DELETE";
  path: string;
  label: string;
  /** Ask once more before doing it, with this text. */
  confirm?: string;
}) {
  const router = useRouter();
  const [asking, setAsking] = useState(false);
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const t = useTranslations("markets");

  async function run() {
    if (confirm && !asking) {
      setAsking(true);
      return;
    }
    setBusy(true);
    const res = await apiCall(method, path);
    setBusy(false);
    setAsking(false);
    setFailed(!res.ok);
    if (res.ok) router.refresh();
  }

  return (
    <span className="inline-flex flex-wrap items-center gap-2">
      <button
        type="button"
        onClick={() => void run()}
        disabled={busy}
        className="text-primary min-h-11 text-sm underline-offset-4 hover:underline disabled:opacity-60"
      >
        {asking && confirm ? confirm : label}
      </button>
      {asking ? (
        <button
          type="button"
          onClick={() => setAsking(false)}
          className="text-text-muted min-h-11 text-sm underline-offset-4 hover:underline"
        >
          {t("cancel")}
        </button>
      ) : null}
      {failed ? (
        <span role="alert" className="text-danger text-sm">
          {t("failed")}
        </span>
      ) : null}
    </span>
  );
}

/** Set a price alert. */
export function AlertForm({
  tenantId,
  market,
  symbols,
}: {
  tenantId: string;
  market: string;
  symbols: string[];
}) {
  const t = useTranslations("markets");
  const router = useRouter();
  const { form, message } = useMarketForm();
  const [symbol, setSymbol] = useState(symbols[0] ?? "");
  const [direction, setDirection] = useState<"above" | "below">("above");
  const [target, setTarget] = useState("");

  async function onSubmit(e: FormEvent<HTMLFormElement>) {
    e.preventDefault();
    const res = await form.submit(() =>
      apiCall("POST", `/tenants/${tenantId}/markets/${market}/alerts`, {
        symbol,
        direction,
        target: target.trim(),
      }),
    );
    if (res) {
      setTarget("");
      router.refresh();
    }
  }

  const id = `alert-${market}`;
  const symbolError = form.fieldError("symbol");
  const targetError = form.fieldError("target");
  return (
    <form onSubmit={onSubmit} noValidate className="flex flex-col gap-2">
      <FormAlert message={symbolError || targetError ? null : message} error={form.error} />
      <div className="flex flex-wrap items-end gap-2">
        <label className="flex flex-col gap-1 text-sm font-medium">
          {t("symbol")}
          <input
            value={symbol}
            onChange={(e) => setSymbol(e.target.value)}
            list={`${id}-symbols`}
            maxLength={20}
            autoComplete="off"
            spellCheck={false}
            aria-invalid={symbolError ? true : undefined}
            className={`${input} w-32 uppercase`}
          />
          <datalist id={`${id}-symbols`}>
            {symbols.map((s) => (
              <option key={s} value={s} />
            ))}
          </datalist>
        </label>
        <label className="flex flex-col gap-1 text-sm font-medium">
          {t("when")}
          <select
            value={direction}
            onChange={(e) => setDirection(e.target.value === "below" ? "below" : "above")}
            className={input}
          >
            <option value="above">{t("above")}</option>
            <option value="below">{t("below")}</option>
          </select>
        </label>
        <label className="flex flex-col gap-1 text-sm font-medium">
          {t("price")}
          <input
            value={target}
            onChange={(e) => setTarget(e.target.value)}
            inputMode="decimal"
            maxLength={17}
            aria-invalid={targetError ? true : undefined}
            className={`${input} w-32`}
          />
        </label>
        <Button type="submit" disabled={form.pending || !symbol.trim() || !target.trim()}>
          {t("setAlert")}
        </Button>
      </div>
      {symbolError ? <p className="text-danger text-sm">{symbolError}</p> : null}
      {targetError ? <p className="text-danger text-sm">{targetError}</p> : null}
    </form>
  );
}

/** Buy or sell with play money at the current price. */
export function TradeForm({
  tenantId,
  market,
  symbols,
}: {
  tenantId: string;
  market: string;
  symbols: string[];
}) {
  const t = useTranslations("markets");
  const router = useRouter();
  const { form, message } = useMarketForm();
  const [symbol, setSymbol] = useState(symbols[0] ?? "");
  const [quantity, setQuantity] = useState("10");

  async function trade(side: "buy" | "sell") {
    const res = await form.submit(() =>
      apiCall("POST", `/tenants/${tenantId}/markets/${market}/practice/trades`, {
        symbol,
        side,
        quantity: Number.parseInt(quantity, 10) || 0,
      }),
    );
    if (res) router.refresh();
  }

  const id = `trade-${market}`;
  const symbolError = form.fieldError("symbol");
  const quantityError = form.fieldError("quantity");
  return (
    <form onSubmit={(e) => e.preventDefault()} noValidate className="flex flex-col gap-2">
      <FormAlert message={symbolError || quantityError ? null : message} error={form.error} />
      <div className="flex flex-wrap items-end gap-2">
        <label className="flex flex-col gap-1 text-sm font-medium">
          {t("symbol")}
          <input
            value={symbol}
            onChange={(e) => setSymbol(e.target.value)}
            list={`${id}-symbols`}
            maxLength={20}
            autoComplete="off"
            spellCheck={false}
            aria-invalid={symbolError ? true : undefined}
            className={`${input} w-32 uppercase`}
          />
          <datalist id={`${id}-symbols`}>
            {symbols.map((s) => (
              <option key={s} value={s} />
            ))}
          </datalist>
        </label>
        <label className="flex flex-col gap-1 text-sm font-medium">
          {t("quantity")}
          <input
            value={quantity}
            onChange={(e) => setQuantity(e.target.value)}
            inputMode="numeric"
            maxLength={8}
            aria-invalid={quantityError ? true : undefined}
            className={`${input} w-28`}
          />
        </label>
        <Button
          type="button"
          disabled={form.pending || !symbol.trim()}
          onClick={() => void trade("buy")}
        >
          {t("buy")}
        </Button>
        <Button
          type="button"
          variant="outline"
          disabled={form.pending || !symbol.trim()}
          onClick={() => void trade("sell")}
        >
          {t("sell")}
        </Button>
      </div>
      {symbolError ? <p className="text-danger text-sm">{symbolError}</p> : null}
      {quantityError ? <p className="text-danger text-sm">{quantityError}</p> : null}
    </form>
  );
}

/**
 * Hand a symbol to the AI CEO as a research goal (with the latest price and
 * headlines). The plan waits for the person to confirm, as usual.
 */
export function ResearchButton({
  tenantId,
  workspaceId,
  market,
  marketName,
  symbol,
}: {
  tenantId: string;
  workspaceId: string;
  market: string;
  marketName: string;
  symbol: string;
}) {
  const t = useTranslations("markets");
  const router = useRouter();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);

  async function research() {
    setBusy(true);
    setFailed(false);
    const info = await apiCall<SymbolView>(
      "GET",
      `/tenants/${tenantId}/markets/${market}/symbols/${encodeURIComponent(symbol)}`,
    );
    const goal = researchGoal(
      (v) => t("researchGoal", v),
      symbol,
      marketName,
      info.ok ? info.data.quote.price : null,
      info.ok ? info.data.news.map((n) => `${n.headline} (${n.source})`) : [],
    );
    const res = await apiCall<ObjectiveDetail>(
      "POST",
      `/tenants/${tenantId}/workspaces/${workspaceId}/objectives`,
      { goal, autonomy: 2, budget: null, idempotency_key: crypto.randomUUID() },
    );
    setBusy(false);
    if (res.ok) router.push(`/orgs/${tenantId}/objectives/${workspaceId}/${res.data.objective.id}`);
    else setFailed(true);
  }

  return (
    <span className="inline-flex items-center gap-2">
      <button
        type="button"
        onClick={() => void research()}
        disabled={busy}
        className="text-primary inline-flex min-h-11 items-center gap-1 text-sm underline-offset-4 hover:underline disabled:opacity-60"
      >
        <Sparkles aria-hidden="true" className="size-4" />
        {busy ? t("researching") : t("research")}
      </button>
      {failed ? (
        <span role="alert" className="text-danger text-sm">
          {t("researchFailed")}
        </span>
      ) : null}
    </span>
  );
}
