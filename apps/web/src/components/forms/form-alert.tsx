"use client";

import { useTranslations } from "next-intl";

import { Alert } from "@/components/ui/alert";
import type { ApiError } from "@/lib/types";

/** The summary message for a failed request, with its reference ID for support. */
export function FormAlert({ message, error }: { message: string | null; error: ApiError | null }) {
  const t = useTranslations("errors");
  if (!message) return null;
  return (
    <Alert tone="danger">
      <p>{message}</p>
      {error?.requestId ? (
        <p className="mt-1 text-sm break-all opacity-80">
          {t("reference", { id: error.requestId })}
        </p>
      ) : null}
    </Alert>
  );
}
