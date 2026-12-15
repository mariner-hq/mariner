import { useState } from "react";
import { Cast, Hand, MoreHorizontal, Pause, Play, QrCode } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { DropdownMenu, DropdownMenuItem } from "@/components/ui/DropdownMenu";
import { MockQr } from "@/components/party/MockQr";
import { WavePattern } from "@/components/WavePattern";
import { ArtImage } from "@/components/ui/ArtImage";
import { ART_BASE_URL } from "@/lib/constants";
import { strings } from "@/lib/strings";
import { useRemoteNowPlaying } from "@/pages/party/use-remote-now-playing";

/** Mobile gesture remote for a cast device. */
export function RemotePage() {
  const { data: nowPlaying } = useRemoteNowPlaying();
  const [paused, setPaused] = useState(false);
  const [pairingOpen, setPairingOpen] = useState(false);
  const togglePaused = () => setPaused((value) => !value);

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
        <DropdownMenu label={strings.remote.moreOptions} trigger={<span className="rounded-full p-2 text-on-surface-variant transition-colors hover:text-on-surface"><MoreHorizontal className="h-5 w-5" /></span>}>
          <DropdownMenuItem onSelect={() => setPairingOpen(true)}>
            <QrCode className="h-4 w-4" aria-hidden="true" />
            {strings.remote.pairingQr}
          </DropdownMenuItem>
        </DropdownMenu>
      </header>

      <main className="relative z-10 flex flex-1 flex-col items-center justify-center gap-6 p-6">
        {/* Tap-to-pause gesture surface (the hint below promises exactly this). */}
        <button
          type="button"
          aria-label={paused ? strings.player.play : strings.player.pause}
          onClick={togglePaused}
          className="flex h-40 w-40 items-center justify-center rounded-full border border-outline-variant/40 bg-surface-container-high/70 backdrop-blur transition-transform motion-allowed:active:scale-95"
        >
          <Hand className="h-20 w-20 text-accent-sea-glass" aria-hidden="true" />
        </button>
        <p className="max-w-60 text-center text-body-md text-on-surface-variant">{strings.remote.hint}</p>

        <div className="flex items-center gap-4">
          <Button
            variant="accent"
            size="icon"
            className="h-16 w-16 rounded-full"
            aria-label={paused ? strings.player.play : strings.player.pause}
            onClick={togglePaused}
          >
            {paused ? <Play className="h-7 w-7 fill-current" /> : <Pause className="h-7 w-7 fill-current" />}
          </Button>
        </div>
      </main>

      {/* Now-playing mini card */}
      <footer className="relative z-10 mx-4 mb-4 rounded-xl border border-outline-variant/30 bg-surface-container-high/90 p-4 backdrop-blur">
        <div className="flex items-center gap-3">
          <ArtImage src={`${ART_BASE_URL}/${nowPlaying.seed}/96/96`} alt="" className="h-14 w-14 rounded-lg object-cover" />
          <div className="min-w-0 flex-1">
            <p className="text-label-md uppercase tracking-wider text-accent-sea-glass">{strings.party.nowPlaying}</p>
            <p className="truncate font-medium text-on-surface">{nowPlaying.title}</p>
            <p className="text-xs text-on-surface-variant">{nowPlaying.episodeLine}</p>
          </div>
          <button
            type="button"
            aria-label={paused ? strings.player.play : strings.player.pause}
            onClick={togglePaused}
            className="flex h-10 w-10 items-center justify-center rounded-full bg-accent-sea-glass text-on-primary"
          >
            {paused ? <Play className="h-5 w-5 fill-current" /> : <Pause className="h-5 w-5 fill-current" />}
          </button>
        </div>
      </footer>

      <Dialog open={pairingOpen} onOpenChange={setPairingOpen} title={strings.remote.pairingQr}>
        <div className="flex flex-col items-center gap-3 py-2">
          <MockQr seed="remote-pairing-0e22" className="h-44 w-44 rounded-md" />
          <p className="text-sm text-on-surface-variant">{strings.remote.device}</p>
        </div>
      </Dialog>
    </div>
  );
}
