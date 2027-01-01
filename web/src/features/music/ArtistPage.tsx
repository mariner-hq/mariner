import { Link, useParams } from "@tanstack/react-router";
import { ArrowLeft } from "lucide-react";
import { ArtImage } from "@/components/ui/ArtImage";
import { Button } from "@/components/ui/Button";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { RouteFallback } from "@/components/ui/RouteFallback";
import { LoadMoreButton } from "@/components/ui/LoadMoreButton";
import { useListingVisit } from "@/hooks/use-listing-visit";
import { useCachedAlbumCovers, useMusicArtist } from "@/features/music/hooks/use-music";
import { strings } from "@/lib/strings";

export function ArtistPage() {
  const { id } = useParams({ from: "/auth-guard/shell/artist/$id" });
  const artist = useMusicArtist(id, useListingVisit());
  const covers = useCachedAlbumCovers();

  if (artist.isLoading) return <RouteFallback />;
  if (artist.isError || !artist.data) {
    return <ErrorState title={strings.music.artistUnavailable} action={<Button asChild variant="outline"><Link to="/music">{strings.music.title}</Link></Button>} />;
  }

  return (
    <div className="space-y-6 py-6">
      <Button asChild variant="ghost" className="min-h-11">
        <Link to="/music"><ArrowLeft className="size-4" aria-hidden="true" />{strings.music.title}</Link>
      </Button>
      <h1 className="browse-title wrap-break-word">{artist.data.artist.name}</h1>
      <section className="space-y-4">
        <h2 className="text-headline-md font-headline-md">{strings.music.albums}</h2>
        {artist.items.length === 0 ? <EmptyState title={strings.music.noAlbums} /> : (
          <ul className="grid grid-cols-2 gap-4 sm:grid-cols-3 lg:grid-cols-4 xl:grid-cols-5">
            {artist.items.map((album) => (
              <li key={album.id}>
                <Link
                  to="/album/$id"
                  params={{ id: album.id }}
                  className="group block rounded-lg"
                >
                  <div className="mb-3 aspect-square overflow-hidden rounded-lg bg-surface-container shadow-lg transition-transform motion-allowed:group-hover:-translate-y-1">
                    <ArtImage src={covers.get(album.id)} alt="" className="size-full object-cover" fallback={<div className="record-sleeve size-full" />} />
                  </div>
                  <span className="block wrap-break-word font-semibold tracking-tight">{album.title}</span>
                  {album.year != null && <span className="text-body-md text-on-surface-variant">{album.year}</span>}
                </Link>
              </li>
            ))}
          </ul>
        )}
        {artist.showFooter && <LoadMoreButton loading={artist.isFetching} recovery={artist.recovery} onLoadMore={artist.loadMore} />}
      </section>
    </div>
  );
}
