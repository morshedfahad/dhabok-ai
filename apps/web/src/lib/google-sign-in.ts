/** Where the "Continue with Google" link goes. */
export function googleStartUrl(next: string, locale: string): string {
  const query = new URLSearchParams({ next, locale });
  return `/api/v1/auth/google/start?${query.toString()}`;
}

const outcomes = ["failed", "denied", "closed", "unavailable"] as const;
export type GoogleOutcome = (typeof outcomes)[number];

/** The `?google=` outcome the API sent the person back with, if any. */
export function googleOutcome(value: string | string[] | undefined): GoogleOutcome | null {
  const raw = Array.isArray(value) ? value[0] : value;
  return (outcomes as readonly string[]).includes(raw ?? "") ? (raw as GoogleOutcome) : null;
}
