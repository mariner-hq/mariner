import { Play, X } from "lucide-react";
import { Button } from "@/components/ui/button";
import { strings } from "@/lib/strings";

export interface PreviouslyOnProps {
  title: string;
  bullets: string[];
  onPlay: () => void;
  onSkip: () => void;
}

/** "Previously on…" recap overlay for episodes (07 previously on). */
export function PreviouslyOn({ title, bullets, onPlay, onSkip }: PreviouslyOnProps) {
  return (
    <div className="absolute inset-0 z-30 flex flex-col items-center justify-center gap-8 bg-overlay-scrim p-6 text-center backdrop-blur-[2px]">
      <button
        type="button"
        aria-label={strings.player.recapSkip}
        onClick={onSkip}
        className="absolute right-6 top-6 rounded-full p-2 text-on-surface transition-colors hover:text-accent-sea-glass"
      >
        <X className="h-5 w-5" />
      </button>
      <div>
        <p className="text-label-md uppercase tracking-[0.2em] text-accent-sea-glass">{strings.player.previouslyOn}</p>
        <h2 className="mt-2 text-headline-lg font-headline-lg text-on-surface">{title}</h2>
      </div>
      {/* Bullets aren't guaranteed unique — index + text keeps keys stable. */}
      <ul className="max-w-lg space-y-3 text-body-lg text-on-surface-variant">
        {bullets.map((bullet, index) => (
          <li key={`${index}-${bullet}`}>{bullet}</li>
        ))}
      </ul>
      <Button variant="accent" className="gap-2" onClick={onPlay}>
        <Play className="h-4 w-4 fill-current" aria-hidden="true" />
        {strings.player.recapPlay}
      </Button>
    </div>
  );
}
