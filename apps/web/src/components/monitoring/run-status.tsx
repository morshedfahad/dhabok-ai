import { useTranslations } from "next-intl";

const KNOWN = ["succeeded", "failed", "queued", "running", "cancelled"] as const;

/** A run's status, with its error code when it failed. */
export function RunStatus({ status, errorCode }: { status: string; errorCode: string | null }) {
  const t = useTranslations("monitoring.status");
  const key = KNOWN.find((k) => k === status) ?? "other";
  const tone =
    key === "failed" ? "text-danger" : key === "succeeded" ? "text-success" : "text-text-muted";
  return (
    <span className="flex flex-col">
      <span className={`font-medium ${tone}`}>{t(key)}</span>
      {errorCode ? (
        <code className="text-text-muted text-xs break-all" dir="ltr">
          {errorCode}
        </code>
      ) : null}
    </span>
  );
}
