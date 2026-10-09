import { useId, useState } from "react";
import { Check, ChevronDown, Info } from "lucide-react";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import { playbackReasonText } from "@/features/player/lib/playback-reason";
import type { QualityOption } from "@/features/player/hooks/use-player";
import type { PlaybackExplanation } from "@/features/player/lib/direct-play";

export interface SettingsQualitySectionProps {
  /** How this item is playing and why — decided under the hood; the tab reads
   *  it to describe the experience honestly without exposing the
   *  direct/remux/HLS mechanics. `null` = undecided. */
  explanation: PlaybackExplanation | null;
  /** Quality tiers from the parsed HLS renditions, Auto first. */
  qualities: QualityOption[];
  activeQuality: string;
  onQualityChange: (id: string) => void;
  /** False when no hls.js instance drives playback (direct, or Safari's
   *  native HLS where variant selection is the browser's job) — the ladder
   *  renders disabled rather than presenting dead controls. */
  controllable?: boolean;
}

/** The quality tab: a plain-language note about how this item is playing and
 *  the rendition ladder (HLS only — direct play has none). */
export function SettingsQualitySection({
  explanation,
  qualities,
  activeQuality,
  onQualityChange,
  controllable = true,
}: SettingsQualitySectionProps) {
  const [whyOpen, setWhyOpen] = useState(false);
  const whyId = useId();
  const mode = explanation?.mode ?? null;
  const description = explanation ? playbackReasonText(explanation.reason) : null;

  return (
    <section aria-label={strings.player.quality}>
      {/* Direct play and remux need no ladder — the note is plain-language
          transparency, never a choice (design 07 P7.6). HLS always
          transcodes with the fixed rendition ladder. */}
      <div className="mb-3 flex items-start gap-2 rounded-lg border border-outline-variant/40 bg-surface-container p-3 text-sm text-on-surface-variant">
        <Info className="mt-0.5 h-4 w-4 shrink-0 text-accent-sea-glass" aria-hidden="true" />
        <span>
          {mode === "direct"
            ? strings.player.directPlayNote
            : mode === "remux"
              ? strings.player.remuxNote
              : strings.player.transcodeReason}
        </span>
      </div>
      {description && (
        <div className="mb-3">
          <button
            type="button"
            aria-expanded={whyOpen}
            aria-controls={whyOpen ? whyId : undefined}
            onClick={() => setWhyOpen((open) => !open)}
            className="inline-flex items-center gap-1 text-sm font-medium text-accent-sea-glass transition-colors hover:text-on-surface"
          >
            {strings.player.why}
            <ChevronDown
              className={cn("h-3.5 w-3.5 transition-transform", whyOpen && "rotate-180")}
              aria-hidden="true"
            />
          </button>
          {whyOpen && (
            <p id={whyId} className="mt-1.5 text-sm text-on-surface-variant">
              {description}
            </p>
          )}
        </div>
      )}
      {mode !== "direct" && mode !== "remux" && (
        <>
          {/* Safari plays HLS natively — the browser picks the rendition; the
              ladder below is for transparency, not interaction. */}
          {!controllable && (
            <p className="mb-3 rounded-lg border border-outline-variant/40 bg-surface-container p-3 text-xs text-on-surface-variant">
              {strings.player.qualityAutoManaged}
            </p>
          )}
          <ul className="space-y-1">
            {qualities.map((quality) => {
              const selected = quality.id === activeQuality;
              return (
                <li key={quality.id}>
                  <button
                    type="button"
                    disabled={!controllable}
                    onClick={() => onQualityChange(quality.id)}
                    className={cn(
                      "flex w-full items-center justify-between rounded-lg px-3 py-2.5 text-left transition-colors",
                      selected ? "bg-secondary-container text-on-secondary-container" : "text-on-surface hover:bg-surface-container",
                      !controllable && "cursor-not-allowed opacity-60",
                    )}
                  >
                    <span>
                      <span className="block text-sm font-medium">{quality.label}</span>
                      <span className="block text-xs text-on-surface-variant">
                        {quality.description ?? quality.bitrate}
                      </span>
                    </span>
                    {selected && <Check className="h-4 w-4 text-accent-sea-glass" aria-hidden="true" />}
                  </button>
                </li>
              );
            })}
          </ul>
        </>
      )}
    </section>
  );
}
