import type { ReactNode } from "react";
import { TriangleAlert, WifiOff } from "lucide-react";
import { MarinerSpinner } from "@/components/mariner-logo/MarinerSpinner";
import { strings } from "@/lib/strings";

export interface PlayerErrorOverlayProps {
  variant: "buffering" | "failure" | "offline";
  message?: string;
  /** Action buttons; the overlay is pointer-events-none so it never blocks the chrome, so these opt back in. */
  children?: ReactNode;
}

/** Buffering is deliberately wordless (only the spinner, labelled for a11y); failure and offline keep their copy. */
export function PlayerErrorOverlay({ variant, message, children }: PlayerErrorOverlayProps) {
  const copy =
    message ??
    (variant === "failure" ? strings.player.playFailure : strings.player.connectionLost);

  const Icon = variant === "failure" ? TriangleAlert : WifiOff;

  return (
    <div
      role={variant === "buffering" ? "status" : undefined}
      aria-label={variant === "buffering" ? strings.player.buffering : undefined}
      className="pointer-events-none absolute inset-0 z-20 flex flex-col items-center justify-center gap-3 bg-black/60 px-6 text-center text-on-media backdrop-blur-sm"
    >
      {variant === "buffering" ? (
        <MarinerSpinner
          size={144}
          className="playback-beacon max-h-[35%] max-w-full"
          accentColor="var(--beacon-sea-glass)"
          aria-hidden="true"
        />
      ) : (
        <Icon className="h-10 w-10 text-on-media/70" aria-hidden="true" />
      )}
      {variant !== "buffering" && <p className="text-body-lg">{copy}</p>}
      {children && <div className="pointer-events-auto">{children}</div>}
    </div>
  );
}
