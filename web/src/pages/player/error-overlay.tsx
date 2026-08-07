import { Loader2, TriangleAlert, WifiOff } from "lucide-react";
import { strings } from "@/lib/strings";

export interface PlayerErrorOverlayProps {
  variant: "buffering" | "failure" | "offline";
}

/** Graceful player states — buffering, play failure, connection lost (07). */
export function PlayerErrorOverlay({ variant }: PlayerErrorOverlayProps) {
  const message =
    variant === "buffering"
      ? strings.player.buffering
      : variant === "failure"
        ? strings.player.playFailure
        : strings.player.connectionLost;

  const Icon = variant === "buffering" ? Loader2 : variant === "failure" ? TriangleAlert : WifiOff;

  return (
    <div className="pointer-events-none absolute inset-0 z-20 flex flex-col items-center justify-center gap-3 bg-black/60 text-on-surface backdrop-blur-sm">
      <Icon
        className={variant === "buffering" ? "h-10 w-10 animate-spin text-accent-sea-glass" : "h-10 w-10 text-on-surface-variant"}
        aria-hidden="true"
      />
      <p className="text-body-lg">{message}</p>
    </div>
  );
}
