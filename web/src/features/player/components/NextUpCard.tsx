import { memo, useEffect, useRef, useState } from "react";
import { Play, X } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Switch } from "@/components/ui/Switch";
import { ArtImage } from "@/components/ui/ArtImage";
import { useModalFocus } from "@/hooks/use-modal-focus";
import { strings } from "@/lib/strings";

export interface NextUpCardProps {
  title: string;
  episodeLabel: string;
  /** Episode title — shown after the label only when it adds information. */
  episodeName?: string;
  /** Runtime in minutes — hidden when unknown. */
  durationMinutes?: number;
  backdropUrl: string | null;
  autoplay: boolean;
  countdownSeconds: number;
  onAutoplayChange: (value: boolean) => void;
  onPlay: () => void;
  onClose: () => void;
  onBackToBrowse?: () => void;
  onCountdownEnd: () => void;
}

/** End-of-playback "Up Next" card. */
export const NextUpCard = memo(function NextUpCard({
  title,
  episodeLabel,
  episodeName,
  durationMinutes,
  backdropUrl,
  autoplay,
  countdownSeconds,
  onAutoplayChange,
  onPlay,
  onClose,
  onBackToBrowse,
  onCountdownEnd,
}: NextUpCardProps) {
  const [remaining, setRemaining] = useState(countdownSeconds);
  const panel = useRef<HTMLDivElement>(null);
  useModalFocus(true, panel, onClose);

  // Latest-value ref so the interval reads the current count without being
  // re-created, and latest-callback refs so it never depends on the props.
  const remainingRef = useRef(remaining);
  useEffect(() => {
    remainingRef.current = remaining;
  }, [remaining]);
  const onCountdownEndRef = useRef(onCountdownEnd);
  useEffect(() => {
    onCountdownEndRef.current = onCountdownEnd;
  });

  // The countdown is one interval owning the decrement and the end event, and
  // `fired` keeps that event single-shot while the interval ticks past zero.
  useEffect(() => {
    if (!autoplay) return;
    let fired = false;
    const interval = setInterval(() => {
      const next = Math.max(0, remainingRef.current - 1);
      remainingRef.current = next;
      setRemaining(next);
      if (next === 0 && !fired) {
        fired = true;
        onCountdownEndRef.current();
      }
    }, 1000);
    return () => clearInterval(interval);
  }, [autoplay]);

  return (
    <div className="pointer-events-auto absolute inset-0 z-30 flex items-center justify-center bg-black/80 p-4">
      <div ref={panel} role="dialog" aria-modal="true" aria-label={strings.player.upNext} tabIndex={-1}
        className="w-full max-w-md overflow-hidden rounded-xl border border-outline-variant bg-surface-container-high shadow-2xl">
        <div className="relative h-40">
          <ArtImage src={backdropUrl} alt="" loading="eager" className="h-full w-full object-cover" />
          <div className="absolute inset-0 bg-gradient-to-t from-surface-container-high to-transparent" />
          <button
            type="button"
            aria-label={strings.player.close}
            onClick={onClose}
            className="absolute end-3 top-3 rounded-full bg-black/50 p-1.5 text-on-media transition-colors hover:text-accent-sea-glass"
          >
            <X className="h-4 w-4" />
          </button>
        </div>
        <div className="p-5">
          <p className="text-label-md uppercase tracking-wider text-accent-sea-glass">{strings.player.upNext}</p>
          <h3 className="mt-1 text-headline-md font-headline-md text-on-surface">{title}</h3>
          <p className="mt-1 text-body-md text-on-surface-variant">
            {episodeLabel && (episodeName ? strings.player.episodeMeta(episodeLabel, episodeName) : episodeLabel)}
          </p>
          {durationMinutes != null && durationMinutes > 0 && (
            <p className="mt-1 text-label-md text-on-surface-variant">{strings.player.durationMinutes(durationMinutes)}</p>
          )}
          <div className="mt-4 flex items-center justify-between gap-3">
            <Button variant="accent" className="gap-2" onClick={onPlay}>
              <Play className="h-4 w-4 fill-current" aria-hidden="true" />
              {strings.detail.play}
            </Button>
            {autoplay && remaining > 0 && (
              <span className="text-numeral-data text-on-surface-variant">
                {strings.player.startingIn(remaining)}
              </span>
            )}
          </div>
          <div className="mt-4 flex items-center justify-between border-t border-outline-variant/30 pt-4">
            <span className="text-sm text-on-surface">{strings.player.autoplayNext}</span>
            <Switch checked={autoplay} onCheckedChange={onAutoplayChange} label={strings.player.autoplayNext} />
          </div>
          {onBackToBrowse && (
            <button
              type="button"
              onClick={onBackToBrowse}
              className="mt-4 w-full text-center text-sm text-on-surface-variant transition-colors hover:text-accent-sea-glass"
            >
              {strings.player.backToBrowse}
            </button>
          )}
        </div>
      </div>
    </div>
  );
});
