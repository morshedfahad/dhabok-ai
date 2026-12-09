import { markPng } from "@dhabok/ui/brand-icons";

export const size = { width: 180, height: 180 };
export const contentType = "image/png";

// iPhone and iPad round the corners themselves.
export default function AppleIcon() {
  return markPng(180, { shape: "square" });
}
