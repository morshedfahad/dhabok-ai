"use client";

import { apiCall } from "@dhabok/ui/api-client";
import { Button } from "@dhabok/ui/button";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";

export function SignOutButton({
  className,
  variant = "outline",
}: {
  className?: string;
  variant?: "outline" | "primary";
}) {
  const t = useTranslations("auth");
  const router = useRouter();
  const [pending, setPending] = useState(false);

  async function signOut() {
    setPending(true);
    await apiCall("POST", "/auth/sign-out");
    router.push("/sign-in");
    router.refresh();
  }

  return (
    <Button variant={variant} size="sm" onClick={signOut} disabled={pending} className={className}>
      {t("signOut")}
    </Button>
  );
}
