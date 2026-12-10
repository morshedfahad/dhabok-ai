"use client";

import { PageError } from "@/components/states/page-states";

export default function Error({
  error,
  reset,
}: {
  error: Error & { digest?: string };
  reset: () => void;
}) {
  return <PageError digest={error.digest} retry={reset} />;
}
