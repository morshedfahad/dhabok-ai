/** Businesses with their own page at /for/<key> (`solutions.<key>` messages). */
export const SOLUTIONS = ["shop", "coaching", "clinic", "dropshipping"] as const;

export type Solution = (typeof SOLUTIONS)[number];

export function isSolution(v: string): v is Solution {
  return (SOLUTIONS as readonly string[]).includes(v);
}
