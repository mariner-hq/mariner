import { Link, useNavigate } from "@tanstack/react-router";
import { ArrowUpRight, Disc3, Headphones } from "lucide-react";
import { MediaRow } from "@/components/media/MediaRow";
import { Button } from "@/components/ui/Button";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { RouteFallback } from "@/components/ui/RouteFallback";
import { LoadMoreButton } from "@/components/ui/LoadMoreButton";
import { useMusicArtists } from "@/features/music/hooks/use-music";
import { useListingVisit } from "@/hooks/use-listing-visit";
import { useHomeFeed } from "@/hooks/use-items";
import { RECENT_SORT } from "@/lib/browse-model";
import { browseSearchDefaults } from "@/lib/browse-search";
import { POSTER_ASPECTS } from "@/lib/constants";
import { isMediaEntry } from "@/lib/library-item";
import { strings } from "@/lib/strings";

export function MusicPage() {
  const feed = useHomeFeed();
  const artists = useMusicArtists(useListingVisit());
  const navigate = useNavigate();
  const libraries = feed.data?.libraries.filter((library) => library.type === "music") ?? [];
  const recentTracks = feed.data?.recently_added
    .filter((row) => row.library.type === "music")
    .flatMap((row) => row.recently_added.filter(isMediaEntry)) ?? [];

  function openTrack(id: string) {
    const track = recentTracks.find(({ item }) => item.id === id)?.item;
    if (track?.album_id) {
      void navigate({ to: "/album/$id", params: { id: track.album_id } });
    } else {
      void navigate({ to: "/item/$id", params: { id } });
    }
  }

  return (
    <div className="space-y-8 py-6">
      <header className="space-y-2">
        <p className="flex items-center gap-2 text-label-md font-label-md uppercase tracking-wider text-accent-sea-glass">
          <Headphones className="size-4" aria-hidden="true" />
          {strings.music.listen}
        </p>
        <h1 className="browse-title">{strings.music.title}</h1>
      </header>
      {(feed.isLoading || artists.isLoading) && <RouteFallback />}
      {feed.isError && !feed.data && (
        <ErrorState title={strings.error.generic} action={<Button variant="outline" onClick={() => void feed.refetch()}>{strings.error.retry}</Button>} />
      )}
      {recentTracks.length > 0 && (
        <MediaRow
          scrollId="music-recent"
          title={strings.home.newMusic}
          items={recentTracks}
          aspect={POSTER_ASPECTS.music}
          onSelect={openTrack}
        />
      )}
      {libraries.length > 0 && (
        <section className="space-y-4">
          <h2 className="text-headline-md font-headline-md">{strings.shell.nav.libraries}</h2>
          <ul className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
            {libraries.map((library) => (
              <li key={library.id}>
                <Link
                  to="/library"
                  search={{ ...browseSearchDefaults(RECENT_SORT), library: library.id }}
                  className="flex min-h-11 items-center gap-3 rounded-lg border border-outline-variant/35 bg-surface-container p-4 hover:bg-surface-container-high"
                >
                  <Disc3 className="size-5 shrink-0 text-accent-sea-glass" aria-hidden="true" />
                  <span className="min-w-0 flex-1 wrap-break-word">{library.name}</span>
                  <ArrowUpRight className="size-4 shrink-0" aria-hidden="true" />
                </Link>
              </li>
            ))}
          </ul>
        </section>
      )}
      {artists.isError && (
        <ErrorState title={strings.music.artistsUnavailable} action={<Button variant="outline" onClick={() => void artists.refetch()}>{strings.error.retry}</Button>} />
      )}
      {artists.items.length > 0 && (
        <section className="space-y-4">
          <h2 className="text-headline-md font-headline-md">{strings.music.artists}</h2>
          <ul className="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
            {artists.items.map((artist) => (
              <li key={artist.id}>
                <Link
                  to="/artist/$id"
                  params={{ id: artist.id }}
                  className="flex min-h-11 items-center justify-between gap-3 rounded-lg border border-outline-variant/35 bg-surface-container px-4 py-3 hover:bg-surface-container-high"
                >
                  <span className="min-w-0 wrap-break-word">{artist.name}</span>
                  <span className="shrink-0 text-body-md text-on-surface-variant">{strings.music.albumCount(artist.album_count)}</span>
                </Link>
              </li>
            ))}
          </ul>
        </section>
      )}
      {artists.showFooter && <LoadMoreButton loading={artists.isFetching} recovery={artists.recovery} onLoadMore={artists.loadMore} />}
      {feed.isSuccess && artists.isSuccess && libraries.length === 0 && artists.items.length === 0 && (
        <EmptyState title={strings.music.empty} body={strings.music.emptyBody} />
      )}
    </div>
  );
}
