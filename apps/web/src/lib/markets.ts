/** Helpers for the Markets page. */

/** The market to show: the one asked for if the organization has it, else the first. */
export function pickMarket(markets: readonly { market: string }[], asked: string): string | null {
  return markets.find((m) => m.market === asked)?.market ?? markets[0]?.market ?? null;
}

/** "up", "down" or "flat" for a change in percent. */
export function trend(change: string | null | undefined): "up" | "down" | "flat" {
  const n = Number(change ?? 0);
  if (!Number.isFinite(n) || n === 0) return "flat";
  return n > 0 ? "up" : "down";
}

/** Value of shares at a price (both decimal text); null if either is missing. */
export function holdingValue(quantity: number, price: string | null | undefined): number | null {
  if (price == null) return null;
  const p = Number(price);
  return Number.isFinite(p) ? quantity * p : null;
}

/** The goal handed to the AI CEO for researching a symbol. */
export function researchGoal(
  template: (values: Record<string, string>) => string,
  symbol: string,
  marketName: string,
  price: string | null,
  headlines: readonly string[],
): string {
  const news = headlines
    .slice(0, 5)
    .map((h) => `- ${h}`)
    .join("\n");
  return template({ symbol, market: marketName, price: price ?? "?", news: news || "-" });
}
