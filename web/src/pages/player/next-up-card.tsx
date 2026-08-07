import { memo, useEffect, useState } from "react";
import { Play, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { ArtImage } from "@/components/ui/art-image";
import { strings } from "@/lib/strings";

export interface NextUpCardProps {
  title: string;
  episodeLabel: string;
  episodeName: string;
  durationMinutes: number;
  backdropUrl: string;
  autoplay: boolean;
  countdownSeconds: number;
  onAutoplayChange: (value: boolean) => void;
  onPlay: () => void;
  onClose: () => void;
  onCountdownEnd: () => void;
}

/** End-of-playback "Up Next" card (07 next up). */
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
  onCountdownEnd,
}: NextUpCardProps) {
  const [remaining, setRemaining] = useState(countdownSeconds);

  // Keep the countdown in sync if the prop changes while mounted.
  useEffect(() => {
    setRemaining(countdownSeconds);
  }, [countdownSeconds]);

  useEffect(() => {
    if (!autoplay) return;
    const interval = setInterval(() => {
      setRemaining((value) => Math.max(0, value - 1));
    }, 1000);
    return () => clearInterval(interval);
  }, [autoplay]);

  useEffect(() => {
    if (autoplay && remaining === 0) onCountdownEnd();
  }, [autoplay, remaining, onCountdownEnd]);

  return (
    <div className="absolute inset-0 z-30 flex items-center justify-center bg-black/80 p-4">
      <div className="w-full max-w-md overflow-hidden rounded-xl border border-outline-variant bg-surface-container-high shadow-2xl">
        <div className="relative h-40">
          <ArtImage src={backdropUrl} alt="" loading="eager" className="h-full w-full object-cover" />
          <div className="absolute inset-0 bg-gradient-to-t from-surface-container-high to-transparent" />
          <button
            type="button"
            aria-label={strings.player.close}
            onClick={onClose}
            className="absolute right-3 top-3 rounded-full bg-black/50 p-1.5 text-on-surface transition-colors hover:text-accent-sea-glass"
          >
            <X className="h-4 w-4" />
          </button>
        </div>
        <div className="p-5">
          <p className="text-label-md uppercase tracking-wider text-accent-sea-glass">{strings.player.upNext}</p>
          <h3 className="mt-1 text-headline-md font-headline-md text-on-surface">{title}</h3>
          <p className="mt-1 text-body-md text-on-surface-variant">
            {episodeLabel} · {episodeName}
          </p>
          <p className="mt-1 text-label-md text-on-surface-variant">{strings.player.durationMinutes(durationMinutes)}</p>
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
        </div>
      </div>
    </div>
  );
});
