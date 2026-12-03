import { encode } from "uqr";

/**
 * A QR code drawn as SVG squares (no HTML strings, no network). Dark modules
 * on a white quiet zone in both themes, which is what scanners expect.
 */
export function QrCode({ value, label }: { value: string; label: string }) {
  const { data, size } = encode(value, { ecc: "M", border: 4 });
  const path = data
    .flatMap((row, y) => row.map((dark, x) => (dark ? `M${x} ${y}h1v1h-1z` : "")))
    .join("");
  return (
    <svg
      role="img"
      aria-label={label}
      viewBox={`0 0 ${size} ${size}`}
      shapeRendering="crispEdges"
      className="size-56 rounded-md bg-white"
    >
      <path d={path} fill="#000" />
    </svg>
  );
}
