import { lazy, Suspense } from "react";
import { strings } from "@/lib/strings";

// Lazy: the QR encoder is only needed once a link is created, so it is kept
// out of the admin chunk (ADR-052/062).
const QRCodeSVG = lazy(async () => {
  const module = await import("qrcode.react");
  return { default: module.QRCodeSVG };
});

/** A real, scannable QR code for a share link. */
export function ShareQr({ value, size = 160 }: { value: string; size?: number }) {
  return (
    <div
      role="img"
      aria-label={strings.admin.shares.scanToJoin}
      className="inline-flex rounded-md bg-white p-2"
    >
      <Suspense fallback={<div style={{ width: size, height: size }} className="animate-pulse bg-surface-container" />}>
        <QRCodeSVG value={value} size={size} />
      </Suspense>
    </div>
  );
}
