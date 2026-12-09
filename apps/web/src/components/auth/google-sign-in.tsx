import { getLocale, getTranslations } from "next-intl/server";

import { Alert } from "@dhabok/ui/alert";
import { buttonVariants } from "@dhabok/ui/button";

import { type GoogleOutcome, googleStartUrl } from "@/lib/google-sign-in";

/** "Continue with Google", above a divider. A full page load, not a fetch: it leaves the site. */
export async function GoogleSignIn({ next }: { next: string }) {
  const t = await getTranslations("auth");
  const locale = await getLocale();
  return (
    <div className="flex flex-col gap-4">
      <a
        href={googleStartUrl(next, locale)}
        className={buttonVariants({ variant: "outline", className: "w-full" })}
      >
        <svg aria-hidden="true" viewBox="0 0 24 24" className="size-5">
          <path
            fill="#4285F4"
            d="M23.5 12.3c0-.8-.1-1.6-.2-2.3H12v4.4h6.5a5.6 5.6 0 0 1-2.4 3.6v3h3.9c2.3-2.1 3.5-5.2 3.5-8.7Z"
          />
          <path
            fill="#34A853"
            d="M12 24c3.2 0 6-1.1 8-2.9l-3.9-3c-1.1.7-2.5 1.2-4.1 1.2-3.1 0-5.8-2.1-6.7-5H1.3v3.1A12 12 0 0 0 12 24Z"
          />
          <path fill="#FBBC05" d="M5.3 14.3a7.2 7.2 0 0 1 0-4.6V6.6h-4a12 12 0 0 0 0 10.8l4-3.1Z" />
          <path
            fill="#EA4335"
            d="M12 4.8c1.8 0 3.3.6 4.6 1.8l3.4-3.4A12 12 0 0 0 1.3 6.6l4 3.1c.9-2.9 3.6-4.9 6.7-4.9Z"
          />
        </svg>
        {t("continueWithGoogle")}
      </a>
      <div className="text-text-muted flex items-center gap-3 text-sm" role="presentation">
        <span className="bg-border h-px flex-1" />
        {t("or")}
        <span className="bg-border h-px flex-1" />
      </div>
    </div>
  );
}

/** Why signing in with Google didn't work. */
export async function GoogleOutcomeAlert({ outcome }: { outcome: GoogleOutcome | null }) {
  if (!outcome) return null;
  const t = await getTranslations("auth");
  const text = {
    failed: t("googleFailed"),
    denied: t("googleDenied"),
    closed: t("googleClosed"),
    unavailable: t("googleUnavailable"),
  }[outcome];
  return <Alert tone={outcome === "denied" ? "info" : "danger"}>{text}</Alert>;
}
