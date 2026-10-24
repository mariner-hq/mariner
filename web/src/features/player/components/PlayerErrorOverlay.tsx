import type { ReactNode } from "react";
import { TriangleAlert, WifiOff } from "lucide-react";
import { MarinerSpinner } from "@/components/mariner-logo/MarinerSpinner";
import { strings } from "@/lib/strings";

export interface PlayerErrorOverlayProps {
  variant: "buffering" | "failure" | "offline";
  /** Overrides the variant's default message. */
  message?: string;
  /** Action buttons — rendered below the message. The overlay itself is
   *  pointer-events-none so it never blocks the chrome underneath, so action
   *  buttons opt back in. */
  children?: ReactNode;
}

/**
 * Graceful player states — buffering, play failure, connection lost (07).
 *
 * The buffering state is deliberately wordless: only the branded Mariner
 * spinner is shown (the status region keeps an accessible label). Failure and
 * offline keep their copy — the user needs to know what went wrong there.
 */
export function PlayerErrorOverlay({ variant, message, children }: PlayerErrorOverlayProps) {
  const copy =
    message ??
    (variant === "failure" ? strings.player.playFailure : strings.player.connectionLost);

  const Icon = variant === "failure" ? TriangleAlert : WifiOff;

  return (
    <div
      role={variant === "buffering" ? "status" : undefined}
      aria-label={variant === "buffering" ? strings.player.buffering : undefined}
      className="pointer-events-none absolute inset-0 z-20 flex flex-col items-center justify-center gap-3 bg-black/60 px-6 text-center text-on-surface backdrop-blur-sm"
    >
      {variant === "buffering" ? (
        <MarinerSpinner size={128} aria-hidden="true" />
      ) : (
        <Icon className="h-10 w-10 text-on-surface-variant" aria-hidden="true" />
      )}
      {variant !== "buffering" && <p className="text-body-lg">{copy}</p>}
      {children && <div className="pointer-events-auto">{children}</div>}
    </div>
  );
}
