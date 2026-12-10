"use client";

import { CircleAlert, RotateCw } from "lucide-react";
import { useTranslations } from "next-intl";

import { Button } from "@dhabok/ui/button";

/** Shown while a page loads: a quiet outline of the page, announced once. */
export function PageLoading() {
  const t = useTranslations("states");
  return (
    <div role="status" aria-live="polite" className="flex flex-col gap-4">
      <span className="sr-only">{t("loading")}</span>
      <div aria-hidden="true" className="bg-surface-muted h-8 w-1/2 animate-pulse rounded-md" />
      <div aria-hidden="true" className="bg-surface-muted h-4 w-3/4 animate-pulse rounded-md" />
      <div aria-hidden="true" className="grid gap-3 md:grid-cols-2">
        <div className="bg-surface-muted rounded-ui h-24 animate-pulse" />
        <div className="bg-surface-muted rounded-ui h-24 animate-pulse" />
      </div>
    </div>
  );
}

/** Shown when a page fails to render: what happened and a way to try again. */
export function PageError({ digest, retry }: { digest?: string | undefined; retry: () => void }) {
  const t = useTranslations("states");
  return (
    <div
      role="alert"
      className="rounded-ui border-border bg-danger-bg text-danger flex flex-col gap-3 border p-4"
    >
      <p className="flex items-start gap-2 font-medium">
        <CircleAlert aria-hidden="true" className="mt-0.5 size-5 shrink-0" />
        {t("failed")}
      </p>
      {digest ? <p className="text-sm">{t("reference", { id: digest })}</p> : null}
      <div>
        <Button variant="outline" onClick={retry}>
          <RotateCw aria-hidden="true" className="size-4" />
          {t("tryAgain")}
        </Button>
      </div>
    </div>
  );
}
