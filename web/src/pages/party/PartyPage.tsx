import { useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { ArrowLeft, Check, Pause, Play, X } from "lucide-react";
import { MockQr } from "@/components/party/mock-qr";
import { Avatar } from "@/components/ui/avatar";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { ArtImage } from "@/components/ui/art-image";
import { ART_BASE_URL } from "@/lib/constants";
import { formatTime } from "@/lib/format";
import { strings } from "@/lib/strings";
import { usePartyContext } from "@/hooks/use-party";

/** Watch-together party mode — ready check → synced session (17). */
export function PartyPage() {
  const { data: party } = usePartyContext();
  const navigate = useNavigate();
  const [session, setSession] = useState(false);
  const [paused, setPaused] = useState(true);
  const position = party.position;

  return (
    <div className="relative min-h-screen overflow-hidden bg-background">
      <ArtImage
        src={`${ART_BASE_URL}/${party.backdropSeed}/1280/720`}
        alt=""
        className="absolute inset-0 h-full w-full object-cover opacity-40"
      />
      <div className="absolute inset-0 bg-gradient-to-t from-background via-background/70 to-background/40" />

      <header className="relative z-10 flex items-center justify-between p-gutter-desktop">
        <button
          type="button"
          aria-label={strings.player.back}
          onClick={() => void navigate({ to: "/" })}
          className="rounded-full p-2 text-on-surface transition-colors hover:bg-surface-variant/50 hover:text-accent-sea-glass"
        >
          <ArrowLeft className="h-5 w-5" />
        </button>
        <span className="text-headline-md font-headline-md text-on-surface">{strings.party.title}</span>
        <button
          type="button"
          aria-label={strings.player.close}
          onClick={() => void navigate({ to: "/" })}
          className="rounded-full p-2 text-on-surface transition-colors hover:bg-surface-variant/50 hover:text-accent-sea-glass"
        >
          <X className="h-5 w-5" />
        </button>
      </header>

      <main className="relative z-10 mx-auto flex min-h-[70vh] w-full max-w-md flex-col items-center justify-center gap-6 p-6">
        {session ? (
          <div className="w-full space-y-4 rounded-xl border border-outline-variant/30 bg-surface-container-high/90 p-6 shadow-2xl backdrop-blur">
            <div className="flex items-center justify-between">
              <Badge variant="accent">{strings.party.watching(party.attendees.length)}</Badge>
              <Badge variant="muted">{strings.party.synced}</Badge>
            </div>
            {paused && <p className="text-sm text-on-surface-variant">{strings.party.pausedBy(party.pausedBy)}</p>}
            <h1 className="text-headline-lg font-headline-lg text-on-surface">{party.sessionTitle}</h1>
            <p className="text-body-md text-on-surface-variant">{party.sessionEpisode}</p>
            <div className="flex items-center gap-3">
              <button
                type="button"
                aria-label={paused ? strings.player.play : strings.player.pause}
                onClick={() => setPaused((value) => !value)}
                className="flex h-12 w-12 items-center justify-center rounded-full bg-accent-sea-glass text-on-primary transition-transform active:scale-95"
              >
                {paused ? <Play className="h-6 w-6 fill-current" /> : <Pause className="h-6 w-6 fill-current" />}
              </button>
              <div className="flex-1">
                <Progress value={(position / party.duration) * 100} className="h-1.5" />
                <p className="mt-1 text-numeral-data text-on-surface-variant">{formatTime(position)}</p>
              </div>
            </div>
            <div className="flex -space-x-2">
              {party.attendees.map((attendee) => (
                <Avatar key={attendee.name} name={attendee.name} src={`${ART_BASE_URL}/${attendee.seed}/96/96`} size="md" className="border-2 border-surface-container-high" />
              ))}
            </div>
          </div>
        ) : (
          <div className="w-full space-y-5 rounded-xl border border-outline-variant/30 bg-surface-container-high/90 p-6 text-center shadow-2xl backdrop-blur">
            <h1 className="text-headline-lg font-headline-lg text-on-surface">{party.readyTitle}</h1>
            <p className="text-label-md text-on-surface-variant">{party.posterMeta}</p>
            <div className="flex justify-center gap-3">
              {party.attendees.map((attendee) => (
                <div key={attendee.name} className="flex flex-col items-center gap-2">
                  <Avatar name={attendee.name} src={`${ART_BASE_URL}/${attendee.seed}/96/96`} size="lg" />
                  <span className="text-xs text-on-surface">{attendee.name}</span>
                  {attendee.ready ? (
                    <span className="flex items-center gap-1 text-xs text-accent-sea-glass">
                      <Check className="h-3 w-3" aria-hidden="true" />
                      {strings.party.ready}
                    </span>
                  ) : (
                    <span className="text-xs text-on-surface-variant">{strings.party.waiting}</span>
                  )}
                </div>
              ))}
            </div>
            <div className="flex flex-col items-center gap-2 rounded-lg border border-dashed border-outline-variant/50 p-4">
              <MockQr seed="party-invite-0e22" className="h-28 w-28 rounded-md" />
              <span className="text-xs text-on-surface-variant">{strings.party.inviteByQr}</span>
            </div>
            <Button variant="accent" className="w-full" onClick={() => setSession(true)}>
              {strings.party.start}
            </Button>
          </div>
        )}
      </main>
    </div>
  );
}
