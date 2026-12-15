import { ArrowUpRight, Users } from "lucide-react";
import { MissingArtwork } from "@/components/media/MissingArtwork";
import { ArtImage } from "@/components/ui/ArtImage";
import { Button } from "@/components/ui/Button";
import { WatchTogetherButton } from "@/features/party/components/WatchTogetherButton";
import type { PartySummary } from "@/features/party/lib/party-types";
import { strings } from "@/lib/strings";

type TogetherSpotlightProps =
  | { room: PartySummary; simple: boolean; onOpen: () => void }
  | { itemId: string; title: string; poster?: string | null; simple: boolean };

export function TogetherSpotlight(props: TogetherSpotlightProps) {
  const poster = "room" in props ? props.room.poster_url : props.poster;
  const hasArt = Boolean(poster) && !props.simple;

  return (
    <article data-art={hasArt || undefined} className="home-together relative isolate flex min-w-0 flex-col overflow-hidden bg-surface-container">
      {hasArt && (
        <div className="absolute inset-0 -z-10" aria-hidden="true">
          <ArtImage
            src={poster}
            alt=""
            className="size-full object-cover"
            fallback={<MissingArtwork className="size-full opacity-35" />}
          />
        </div>
      )}
      <div className="home-together-content flex flex-1 flex-col justify-between gap-8 p-4 md:p-6">
        <p className="spotlight-label">
          <Users aria-hidden="true" />
          {strings.home.watchTogether}
        </p>
        {"room" in props ? (
          <div className="min-w-0">
            <p className="mb-2 flex flex-wrap items-center gap-2 text-label-md">
              <span className="size-2 rounded-full bg-accent-sea-glass" aria-hidden="true" />
              {props.room.state === "live" ? strings.party.live : strings.party.lobby}
            </p>
            <h2 className="wrap-break-word text-body-lg font-semibold md:text-headline-md md:font-headline-md">{props.room.item_title}</h2>
            <p className="mt-2 text-body-md">{strings.home.roomHost(props.room.created_by_name, props.room.seat_count)}</p>
            <Button type="button" variant="outline" className="mt-4 min-h-11 max-w-full whitespace-normal text-start" onClick={props.onOpen}>
              {strings.home.openRoom}
              <ArrowUpRight className="size-4" aria-hidden="true" />
            </Button>
          </div>
        ) : (
          <div className="min-w-0">
            <h2 className="wrap-break-word text-body-lg font-semibold md:text-headline-md md:font-headline-md">{strings.home.roomInvitation}</h2>
            <p className="mt-2 mb-4 line-clamp-2 wrap-break-word text-body-md">{props.title}</p>
            <WatchTogetherButton itemId={props.itemId} />
          </div>
        )}
      </div>
    </article>
  );
}
