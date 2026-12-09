/** Words of 3+ letters, lowercased (any script). */
export function words(text: string): Set<string> {
  const out = new Set<string>();
  for (const m of text.toLowerCase().matchAll(/[\p{L}\p{M}\p{N}]{3,}/gu)) out.add(m[0]);
  return out;
}

const STOP = new Set(["and", "the", "for", "with", "our", "who", "that", "this", "from", "are"]);

/**
 * Orders `items` by how many words of `description` they share with the
 * item's text; ties keep their order. Returns the ranked items and the ids
 * that share at least one word.
 */
export function rank<T extends { id: string }>(
  description: string,
  items: readonly T[],
  textOf: (item: T) => string,
): { ranked: T[]; matched: Set<string> } {
  const wanted = [...words(description)].filter((w) => !STOP.has(w));
  const scored = items.map((item, i) => {
    const have = words(textOf(item));
    // A word matches when one starts with the other ("market" ~ "marketing").
    const score = wanted.filter((w) =>
      [...have].some((h) => h.startsWith(w) || w.startsWith(h)),
    ).length;
    return { item, i, score };
  });
  scored.sort((a, b) => b.score - a.score || a.i - b.i);
  return {
    ranked: scored.map((s) => s.item),
    matched: new Set(scored.filter((s) => s.score > 0).map((s) => s.item.id)),
  };
}
