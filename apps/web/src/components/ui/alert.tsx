import { CircleAlert, CircleCheck, Info } from "lucide-react";
import type { ReactNode } from "react";

import { cn } from "@/lib/cn";

const styles = {
  info: { box: "bg-surface-muted text-text", Icon: Info },
  success: { box: "bg-success-bg text-success", Icon: CircleCheck },
  danger: { box: "bg-danger-bg text-danger", Icon: CircleAlert },
} as const;

/** An inline message. `role="alert"` for errors so screen readers announce them. */
export function Alert({
  tone = "info",
  children,
  className,
}: {
  tone?: keyof typeof styles;
  children: ReactNode;
  className?: string;
}) {
  const { box, Icon } = styles[tone];
  return (
    <div
      role={tone === "danger" ? "alert" : "status"}
      className={cn("rounded-ui border-border flex items-start gap-3 border p-4", box, className)}
    >
      <Icon aria-hidden="true" className="mt-0.5 size-5 shrink-0" />
      <div className="min-w-0 flex-1">{children}</div>
    </div>
  );
}
