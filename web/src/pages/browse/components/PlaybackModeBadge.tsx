import { useMemo } from "react";
import { Info } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { Tooltip } from "@/components/ui/Tooltip";
import { explainPlaybackMode } from "@/features/player/lib/direct-play";
import { playbackModeLabel, playbackReasonText } from "@/features/player/lib/playback-reason";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type TechnicalSummary = components["schemas"]["TechnicalSummaryResponse"];

/** A detached <video> probes codec support the same way the player's element
 *  does (`canPlayType` is element-independent). Module-level so the badge never
 *  builds one per render. */
let probe: HTMLVideoElement | null = null;
function capabilityProbe(): HTMLVideoElement | null {
  if (typeof document === "undefined") return null;
  probe ??= document.createElement("video");
  return probe;
}

/** Pre-play hint of how this item will play on the current device, with the
 *  reason behind it. Renders nothing until the item is probed. */
export function PlaybackModeBadge({ summary }: { summary: TechnicalSummary | null }) {
  const explanation = useMemo(
    () => (summary ? explainPlaybackMode(capabilityProbe(), summary) : null),
    [summary],
  );
  if (!explanation) return null;

  return (
    <span className="inline-flex items-center gap-1.5">
      <Badge variant="outline">{playbackModeLabel(explanation.mode)}</Badge>
      <Tooltip content={playbackReasonText(explanation.reason)} side="top">
        <button
          type="button"
          aria-label={strings.common.moreInfo}
          className="shrink-0 text-on-surface-variant/60 transition-colors hover:text-on-surface"
        >
          <Info className="h-3.5 w-3.5" aria-hidden="true" />
        </button>
      </Tooltip>
    </span>
  );
}
