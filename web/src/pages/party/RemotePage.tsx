import { useState } from "react";
import { Cast, Hand, MoreHorizontal, Pause, Play, SkipForward } from "lucide-react";
import { Button } from "@/components/ui/button";
import { WavePattern } from "@/components/wave-pattern";
import { ART_BASE_URL } from "@/lib/constants";
import { strings } from "@/lib/strings";
import { useRemoteNowPlaying } from "@/hooks/use-party";

/** Mobile gesture remote for a cast device (17). */
export function RemotePage() {
  const { data: nowPlaying } = useRemoteNowPlaying();
  const [paused, setPaused] = useState(false);

  return (
    <div className="maritime-gradient vignette relative flex min-h-screen flex-col overflow-hidden">
      <div className="pointer-events-none absolute inset-0 opacity-5">
        <WavePattern fill className="h-full w-full text-on-surface" />
      </div>

      <header className="relative z-10 flex items-center justify-between px-gutter-mobile py-4">
        <span className="flex items-center gap-2 text-sm text-on-surface-variant">
          <Cast className="h-5 w-5 text-accent-sea-glass" aria-hidden="true" />
          {strings.remote.device}
        </span>
        <button type="button" aria-label={strings.remote.moreOptions} className="rounded-full p-2 text-on-surface-variant transition-colors hover:text-on-surface">
          <MoreHorizontal className="h-5 w-5" />
        </button>
      </header>

      <main className="relative z-10 flex flex-1 flex-col items-center justify-center gap-6 p-6">
        <div className="flex h-40 w-40 items-center justify-center rounded-full border border-outline-variant/40 bg-surface-container-high/70 backdrop-blur">
          <Hand className="h-20 w-20 text-accent-sea-glass" aria-hidden="true" />
        </div>
        <p className="max-w-60 text-center text-body-md text-on-surface-variant">{strings.remote.hint}</p>

        <div className="flex items-center gap-4">
          <Button
            variant="accent"
            size="icon"
            className="h-16 w-16 rounded-full"
            aria-label={paused ? strings.player.play : strings.player.pause}
            onClick={() => setPaused((value) => !value)}
          >
            {paused ? <Play className="h-7 w-7 fill-current" /> : <Pause className="h-7 w-7 fill-current" />}
          </Button>
          <Button variant="outline" size="icon" className="h-12 w-12 rounded-full" aria-label={strings.remote.next}>
            <SkipForward className="h-5 w-5 fill-current" />
          </Button>
        </div>
      </main>

      {/* Now-playing mini card (17) */}
      <footer className="relative z-10 mx-4 mb-4 rounded-xl border border-outline-variant/30 bg-surface-container-high/90 p-4 backdrop-blur">
        <div className="flex items-center gap-3">
          <img src={`${ART_BASE_URL}/${nowPlaying.seed}/96/96`} alt="" className="h-14 w-14 rounded-lg object-cover" />
          <div className="min-w-0 flex-1">
            <p className="text-label-md uppercase tracking-wider text-accent-sea-glass">{strings.party.nowPlaying}</p>
            <p className="truncate font-medium text-on-surface">{nowPlaying.title}</p>
            <p className="text-xs text-on-surface-variant">{nowPlaying.episodeLine} · {strings.party.queue(4)}</p>
          </div>
          <button
            type="button"
            aria-label={paused ? strings.player.play : strings.player.pause}
            onClick={() => setPaused((value) => !value)}
            className="flex h-10 w-10 items-center justify-center rounded-full bg-accent-sea-glass text-on-primary"
          >
            {paused ? <Play className="h-5 w-5 fill-current" /> : <Pause className="h-5 w-5 fill-current" />}
          </button>
        </div>
      </footer>
    </div>
  );
}
