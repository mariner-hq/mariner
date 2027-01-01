import { listingNavigation, useListingVisit } from "@/hooks/use-listing-visit";
import { COLLECTIONS_DEFAULT_SEARCH } from "@/pages/collections/collection-sort";
import { useState } from "react";
import { Link, useNavigate, useParams, useSearch } from "@tanstack/react-router";
import { ChevronRight, Trash2, X } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { PosterGridSkeleton } from "@/components/media/PosterGridSkeleton";
import { Dialog } from "@/components/ui/Dialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadMoreButton } from "@/components/ui/LoadMoreButton";
import { useCollection, useDeleteCollection, useRemoveFromCollection } from "@/hooks/use-collections";
import { entryPosterCard, entryRoute, isTvEntry, type LibraryItemResponse } from "@/lib/library-item";
import type { ViewMode } from "@/lib/constants";
import { strings } from "@/lib/strings";
import { BrowseToolbar } from "@/components/browse/BrowseToolbar";
import { useBrowseEntries } from "@/hooks/use-browse";
import { filterParams, type FilterParams } from "@/lib/browse-model";
import { gridIsLoading, mergeBrowseState } from "@/lib/browse-search";
import { LibraryGrid } from "@/pages/browse/components/LibraryGrid";

/** Collection detail: item/show grid with per-card remove and delete. Episodes collapse into their show. */
export function CollectionDetailPage() {
  const { id } = useParams({ from: "/auth-guard/shell/collections/$id" });
  const visit = useListingVisit();
  const search = useSearch({ from: "/auth-guard/shell/collections/$id" });
  const { sort, view } = search;
  const filters = filterParams(search);
  const navigate = useNavigate();
  const { data: collection, isPending } = useCollection(id);
  const {
    items,
    total,
    showFooter,
    loadMore, recovery,
    isLoading,
    isFetching,
    isError: itemsError,
    refetch: refetchItems,
  } = useBrowseEntries({ kind: "collection", id }, sort, filters, visit);
  const removeFromCollection = useRemoveFromCollection();
  const deleteCollection = useDeleteCollection();
  const [deleteOpen, setDeleteOpen] = useState(false);

  function navigateBrowse(next: { sort?: string; filters?: FilterParams; view?: ViewMode }) {
    const merged = mergeBrowseState({ sort, view, filters }, next);
    void navigate({
      state: listingNavigation(visit, next),
      to: "/collections/$id",
      params: { id },
      search: { sort: merged.sort, view: merged.view, ...merged.filters },
    });
  }

  function goToEntry(entry: LibraryItemResponse) {
    const route = entryRoute(entry);
    void navigate({ to: route.to, params: { id: route.id } });
  }

  async function confirmDelete() {
    try {
      await deleteCollection.mutateAsync(id);
      void navigate({ to: "/collections", search: COLLECTIONS_DEFAULT_SEARCH });
    } catch {
      // deleteCollection.isPending re-enables the confirm button on failure.
    }
  }

  const contentLoading = gridIsLoading(items.length, { isLoading, isFetching, total });

  // Only the collection record loads full-page; a filtering grid reload stays inside
  // the content area so the toolbar survives it.
  if (isPending || (isLoading && !collection)) {
    return (
      <div className="py-4">
        <div className="mb-8 h-10 w-48 animate-pulse rounded bg-surface-container-high" />
        <PosterGridSkeleton count={10} className="mt-0" />
      </div>
    );
  }

  if (!collection) {
    return <EmptyState title={strings.detail.notFound} body={strings.detail.notFoundBody} />;
  }

  return (
    <div className="py-4">
      <nav className="flex items-center gap-1.5 text-label-md text-on-surface-variant">
        <Link to="/collections" search={COLLECTIONS_DEFAULT_SEARCH} className="transition-colors hover:text-on-surface">
          {strings.collections.breadcrumb}
        </Link>
        <ChevronRight className="h-3.5 w-3.5" aria-hidden="true" />
        <span className="text-on-surface">{collection.name}</span>
      </nav>

      <div className="mt-4">
        <BrowseToolbar
          heading={
            <div>
              <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">
                {collection.name}
              </h1>
              <p className="mt-2 text-numeral-data text-on-surface-variant">
                {strings.library.items(total > 0 ? total : items.length)}
              </p>
            </div>
          }
          sort={sort}
          filters={filters}
          view={view}
          onSortChange={(next) => navigateBrowse({ sort: next })}
          onFiltersChange={(next) => navigateBrowse({ filters: next })}
          onViewChange={(next) => navigateBrowse({ view: next })}
          actions={
            <Button
              variant="outline"
              className="shrink-0 gap-2"
              onClick={() => setDeleteOpen(true)}
            >
              <Trash2 className="h-4 w-4" aria-hidden="true" />
              {strings.collections.deleteCollection}
            </Button>
          }
        />
      </div>

      {removeFromCollection.isError && <p role="alert" className="text-error">{strings.error.generic}</p>}
      {itemsError && (
        <ErrorState
          className="mt-6"
          title={strings.error.generic}
          action={
            <Button variant="outline" size="sm" onClick={() => void refetchItems()}>
              {strings.error.retry}
            </Button>
          }
        />
      )}

      {!itemsError &&
        (contentLoading ? (
          <PosterGridSkeleton count={10} className="mt-6" />
        ) : items.length === 0 ? (
          <EmptyState title={strings.collections.noItemsTitle} body={strings.collections.noItemsBody} />
        ) : (
          <LibraryGrid
            entries={items}
            view={view}
            onSelect={goToEntry}
            overlayAction={(entry) => {
              const isShow = isTvEntry(entry);
              const title = entryPosterCard(entry).title;
              return (
                <button
                  type="button"
                  aria-label={strings.collections.removeItem(title ?? (isShow ? entry.show.id : entry.item.id))}
                  onClick={() =>
                    removeFromCollection.mutate({
                      collectionId: id,
                      ...(isShow ? { show_id: entry.show.id } : { media_item_id: entry.item.id }),
                    })
                  }
                  disabled={removeFromCollection.isPending}
                  className="flex h-7 w-7 items-center justify-center rounded-full border border-outline-variant bg-surface-container-high text-on-surface shadow-lg transition-colors hover:bg-error hover:text-on-error disabled:pointer-events-none disabled:opacity-50"
                >
                  <X className="h-4 w-4" />
                </button>
              );
            }}
          />
        ))}

      {showFooter && !contentLoading && (
        <div className="mt-8 flex justify-center">
          <LoadMoreButton recovery={recovery} loading={isFetching} onLoadMore={loadMore} />
        </div>
      )}

      <Dialog
        open={deleteOpen}
        onOpenChange={setDeleteOpen}
        title={strings.collections.deleteCollectionTitle}
        description={strings.collections.deleteCollectionBody}
      >
        {deleteCollection.isError && <p role="alert" className="text-error">{strings.error.generic}</p>}
        <div className="flex justify-end gap-3">
          <Button variant="ghost" onClick={() => setDeleteOpen(false)}>
            {strings.common.cancel}
          </Button>
          <Button variant="destructive" onClick={() => void confirmDelete()} disabled={deleteCollection.isPending}>
            {deleteCollection.isPending ? strings.collections.deleting : strings.collections.deleteCollection}
          </Button>
        </div>
      </Dialog>
    </div>
  );
}
