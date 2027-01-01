import { COLLECTIONS_DEFAULT_SEARCH } from "@/pages/collections/collection-sort";
import { useState } from "react";
import { Link, useNavigate, useParams, useSearch } from "@tanstack/react-router";
import { ChevronRight, Pencil, Sparkles, Trash2 } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { PosterGridSkeleton } from "@/components/media/PosterGridSkeleton";
import { usePosterDefault } from "@/components/media/PosterHoverProvider";
import { ViewToggle } from "@/components/browse/ViewToggle";
import { VIEW_OPTIONS } from "@/components/browse/browse-options";
import { Dialog } from "@/components/ui/Dialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadMoreButton } from "@/components/ui/LoadMoreButton";
import { useListingVisit } from "@/hooks/use-listing-visit";
import {
  useDeleteSmartPlaylist,
  useSmartPlaylist,
  useSmartPlaylistItems,
} from "@/hooks/use-smart-playlists";
import { entryPosterCard, entryRoute, type LibraryItemResponse } from "@/lib/library-item";
import type { ViewMode } from "@/lib/constants";
import { genreLabel } from "@/lib/format";
import { strings } from "@/lib/strings";
import { LibraryGrid } from "@/pages/browse/components/LibraryGrid";
import { useGenres } from "@/hooks/use-genres";
import { useLibraries } from "@/hooks/use-libraries";
import { usePersonNames } from "@/hooks/use-people";
import { personIdsInFilterNode, summarizeFilterNode } from "./smart-playlist-rules";

/** Smart playlist detail: badge, filter summary, and the evaluated listing.
 *  The saved filter and sort define the result set; only the view is a URL override. */
export function SmartPlaylistDetailPage() {
  const { id } = useParams({ from: "/auth-guard/shell/smart-playlists/$id" });
  const search = useSearch({ from: "/auth-guard/shell/smart-playlists/$id" });
  const { view } = search;
  const navigate = useNavigate();
  const { data: playlist, isPending } = useSmartPlaylist(id);
  const { items, total, showFooter, loadMore, recovery, isLoading, isFetching, isError, refetch } = useSmartPlaylistItems(id, useListingVisit());
  const deletePlaylist = useDeleteSmartPlaylist();
  const [deleteOpen, setDeleteOpen] = useState(false);
  // Stored rules carry ids; the summary reads names.
  const { data: genres = [] } = useGenres();
  const { data: libraries = [] } = useLibraries();
  const personNames = usePersonNames(personIdsInFilterNode(playlist?.rules));

  usePosterDefault(items.map(entryPosterCard).find((item) => item.poster_url)?.poster_url ?? null);

  function navigateView(next: ViewMode) {
    void navigate({
      to: "/smart-playlists/$id",
      params: { id },
      // Ordering comes from the saved sorts; only the view is a URL concern here.
      search: { view: next },
    });
  }

  function goToEntry(entry: LibraryItemResponse) {
    const route = entryRoute(entry);
    void navigate({ to: route.to, params: { id: route.id } });
  }

  const contentLoading = items.length === 0 && (isLoading || isFetching);

  // Only the playlist record loads as a whole page; re-evaluating after a view
  // change stays inside the content area.
  if (isPending || (isLoading && !playlist)) {
    return (
      <div className="py-4">
        <div className="mb-8 h-10 w-56 animate-pulse rounded bg-surface-container-high" />
        <PosterGridSkeleton count={10} className="mt-0" />
      </div>
    );
  }

  if (!playlist) {
    return <EmptyState title={strings.detail.notFound} body={strings.detail.notFoundBody} />;
  }

  async function confirmDelete() {
    try {
      await deletePlaylist.mutateAsync(id);
      void navigate({ to: "/collections", search: COLLECTIONS_DEFAULT_SEARCH });
    } catch {
      // deletePlaylist.isPending re-enables the confirm button on failure.
    }
  }

  return (
    <div className="py-4">
      <nav className="flex items-center gap-1.5 text-label-md text-on-surface-variant">
        <Link to="/collections" search={COLLECTIONS_DEFAULT_SEARCH} className="transition-colors hover:text-on-surface">
          {strings.collections.breadcrumb}
        </Link>
        <ChevronRight className="h-3.5 w-3.5" aria-hidden="true" />
        <span className="text-on-surface">{playlist.name}</span>
      </nav>

      <div className="mb-8 mt-4 flex items-start justify-between gap-4 border-b border-outline-variant/30 pb-4">
        <div>
          <h1 className="flex flex-wrap items-center gap-3 text-display-hero font-display-hero tracking-tight text-on-surface">
            {playlist.name}
            <Badge variant="accent" className="w-fit" title={strings.collections.autoUpdatingTooltip}>
              <Sparkles className="h-3 w-3" aria-hidden="true" />
              {strings.collections.autoUpdating}
            </Badge>
          </h1>
          <p className="mt-2 text-body-md text-on-surface-variant">
            {summarizeFilterNode(playlist.rules, {
              genreName: (genreId) => {
                const match = genres.find((genre) => genre.id === genreId);
                return match && genreLabel(match.key, match.name);
              },
              libraryName: (libraryId) => libraries.find((library) => library.id === libraryId)?.name,
              personName: (personId) => personNames.get(personId),
            })}
          </p>
          <p className="mt-1 text-numeral-data text-on-surface-variant">{strings.library.items(total)}</p>
        </div>
        <div className="flex shrink-0 items-center gap-3">
          <ViewToggle label={strings.library.viewMode} value={view} options={VIEW_OPTIONS} onChange={navigateView} />
          <Button
            variant="outline"
            className="gap-2"
            onClick={() => void navigate({ to: "/smart-playlists/$id/edit", params: { id } })}
          >
            <Pencil className="h-4 w-4" aria-hidden="true" />
            {strings.collections.editPlaylist}
          </Button>
          <Button variant="outline" className="gap-2" onClick={() => setDeleteOpen(true)}>
            <Trash2 className="h-4 w-4" aria-hidden="true" />
            {strings.collections.deletePlaylist}
          </Button>
        </div>
      </div>

      {isError && (
        <ErrorState
          title={strings.error.generic}
          action={
            <Button variant="outline" onClick={() => void refetch()}>
              {strings.error.retry}
            </Button>
          }
        />
      )}

      {!isError &&
        (contentLoading ? (
          <PosterGridSkeleton count={10} className="mt-0" />
        ) : items.length === 0 ? (
          <EmptyState title={strings.collections.noMatchesTitle} />
        ) : (
          <LibraryGrid entries={items} view={view} onSelect={goToEntry} />
        ))}

      {showFooter && !contentLoading && (
        <div className="mt-8 flex justify-center">
          <LoadMoreButton recovery={recovery} loading={isFetching} onLoadMore={loadMore} />
        </div>
      )}

      <Dialog
        open={deleteOpen}
        onOpenChange={setDeleteOpen}
        title={strings.collections.deletePlaylistTitle}
        description={strings.collections.deletePlaylistBody}
      >
        {deletePlaylist.isError && <p role="alert" className="text-error">{strings.error.generic}</p>}
        <div className="flex justify-end gap-3">
          <Button variant="ghost" onClick={() => setDeleteOpen(false)}>
            {strings.common.cancel}
          </Button>
          <Button variant="destructive" onClick={() => void confirmDelete()} disabled={deletePlaylist.isPending}>
            {deletePlaylist.isPending ? strings.collections.deleting : strings.collections.deletePlaylist}
          </Button>
        </div>
      </Dialog>
    </div>
  );
}
