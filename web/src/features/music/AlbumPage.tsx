import { Link, useParams } from "@tanstack/react-router";
import { ArrowLeft, Disc3, Play, Shuffle } from "lucide-react";
import { MissingArtwork } from "@/components/media/MissingArtwork";
import { ArtImage } from "@/components/ui/ArtImage";
import { Button } from "@/components/ui/Button";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadMoreButton } from "@/components/ui/LoadMoreButton";
import { useListingVisit } from "@/hooks/use-listing-visit";
import { RouteFallback } from "@/components/ui/RouteFallback";
import { MusicTrackList } from "@/features/music/components/MusicTrackList";
import { useAlbumTracks, useMusicAlbum } from "@/features/music/hooks/use-music";
import { useAlbumPlayback } from "@/features/music/hooks/use-album-playback";
import { strings } from "@/lib/strings";

export function AlbumPage() {
  const { id } = useParams({ from: "/auth-guard/shell/album/$id" });
  return <AlbumContent key={id} id={id} />;
}

function AlbumContent({ id }: { id: string }) {
  const album = useMusicAlbum(id);
  const tracks = useAlbumTracks(id, useListingVisit());
  const playback = useAlbumPlayback(id);
  if (album.isLoading) return <RouteFallback />;
  if (!album.data) {
    return <ErrorState title={strings.music.albumUnavailable} action={<Button asChild variant="outline"><Link to="/music">{strings.music.title}</Link></Button>} />;
  }

  const { album: detail, artist } = album.data;
  const cover = tracks.items.find((track) => track.poster_url)?.poster_url;
  const busy = playback.status === "loading";
  const canPlay = tracks.items.some((track) => track.missing_since == null);

  return (
    <div className="space-y-6 py-6">
      <Button asChild variant="ghost" className="min-h-11">
        <Link to="/artist/$id" params={{ id: artist.id }}><ArrowLeft className="size-4" aria-hidden="true" />{artist.name}</Link>
      </Button>
      <div className="album-stage grid items-start gap-8 md:grid-cols-3">
        <div className="mx-auto aspect-square w-2/3 max-w-md overflow-hidden rounded-xl bg-surface-container shadow-2xl md:sticky md:top-28 md:w-full">
          <ArtImage src={cover} alt="" loading="eager" className="size-full object-cover" fallback={<MissingArtwork className="size-full" />} />
        </div>
        <section className="min-w-0 space-y-4 md:col-span-2">
          <p className="flex items-center gap-2 text-label-md font-label-md uppercase tracking-wider text-accent-sea-glass">
            <Disc3 className="size-4" aria-hidden="true" />{strings.music.album}
          </p>
          <h1 className="wrap-break-word text-display-hero font-display-hero">{detail.title}</h1>
          <p className="text-body-lg text-on-surface-variant">{artist.name}{detail.year != null && ` · ${detail.year}`}</p>
          {canPlay && (
            <div className="detail-actions flex flex-wrap gap-3" aria-busy={busy}>
              <Button type="button" className="min-h-11" variant="accent" disabled={busy} onClick={() => void playback.play()}>
                <Play className="size-4 fill-current" aria-hidden="true" />{strings.music.playAlbum}
              </Button>
              <Button type="button" className="min-h-11" variant="outline" disabled={busy} onClick={() => void playback.play({ shuffle: true })}>
                <Shuffle className="size-4" aria-hidden="true" />{strings.music.shuffle}
              </Button>
            </div>
          )}
          {playback.status === "error" && <p role="alert" className="text-body-md text-error">{strings.music.queueUnavailable}</p>}
          <h2 className="pt-4 text-headline-md font-headline-md">{strings.music.tracks}</h2>
          {tracks.isLoading && <RouteFallback />}
          <MusicTrackList
            tracks={tracks.items}
            activeId={playback.activeId}
            playing={playback.playing}
            busy={busy}
            onPlay={(trackId) => {
              if (playback.activeId === trackId) playback.toggle?.();
              else void playback.play({ trackId });
            }}
          />
          {tracks.isError ? (
            <ErrorState title={strings.music.tracksUnavailable} action={<Button variant="outline" onClick={() => void tracks.refetch()}>{strings.error.retry}</Button>} />
          ) : tracks.isSuccess && tracks.total === 0 ? (
            <EmptyState title={strings.music.noTracks} />
          ) : tracks.showFooter && <LoadMoreButton recovery={tracks.recovery} loading={tracks.isFetching} onLoadMore={tracks.loadMore} />}
        </section>
      </div>
    </div>
  );
}
