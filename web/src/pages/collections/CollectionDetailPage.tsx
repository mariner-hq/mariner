import { useState } from "react";
import { Link, useNavigate, useParams } from "@tanstack/react-router";
import { ChevronRight, Trash2, X } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { PosterCard } from "@/components/media/PosterCard";
import { PosterGridSkeleton } from "@/components/media/PosterGridSkeleton";
import { Dialog } from "@/components/ui/Dialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadMoreButton } from "@/components/ui/LoadMoreButton";
import {
  useCollection,
  useCollectionItems,
  useDeleteCollection,
  useRemoveFromCollection,
} from "@/hooks/use-collections";
import { entryId, entryPosterCard, isTvEntry } from "@/lib/library-item";
import { strings } from "@/lib/strings";

/** Collection detail — item/show grid with per-card remove and a delete
 *  action (08, P8.2). Episodes never appear: they collapse into their show. */
export function CollectionDetailPage() {
  const { id } = useParams({ from: "/auth-guard/shell/collections/$id" });
  const navigate = useNavigate();
  const { data: collection, isPending } = useCollection(id);
  const { items, hasMore, loadMore, isLoading, isFetching, isError: itemsError, refetch: refetchItems } = useCollectionItems(id);
  const removeFromCollection = useRemoveFromCollection();
  const deleteCollection = useDeleteCollection();
  const [deleteOpen, setDeleteOpen] = useState(false);

  if (isPending || isLoading) {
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

  async function confirmDelete() {
    try {
      await deleteCollection.mutateAsync(id);
      void navigate({ to: "/collections" });
    } catch {
      // deleteCollection.isPending re-enables the confirm button on failure.
    }
  }

  return (
    <div className="py-4">
      <nav className="flex items-center gap-1.5 text-label-md text-on-surface-variant">
        <Link to="/collections" className="transition-colors hover:text-on-surface">
          {strings.collections.breadcrumb}
        </Link>
        <ChevronRight className="h-3.5 w-3.5" aria-hidden="true" />
        <span className="text-on-surface">{collection.name}</span>
      </nav>

      <div className="mb-8 mt-4 flex items-end justify-between gap-4 border-b border-outline-variant/30 pb-4">
        <div>
          <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">{collection.name}</h1>
          <p className="mt-2 text-numeral-data text-on-surface-variant">{strings.library.items(collection.item_count)}</p>
        </div>
        <Button
          variant="outline"
          size="sm"
          className="shrink-0 gap-2"
          onClick={() => setDeleteOpen(true)}
        >
          <Trash2 className="h-4 w-4" aria-hidden="true" />
          {strings.collections.deleteCollection}
        </Button>
      </div>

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

      {!itemsError && items.length === 0 && (
        <EmptyState title={strings.collections.noItemsTitle} body={strings.collections.noItemsBody} />
      )}

      {!itemsError && items.length > 0 && (
        <div className="grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 sm:gap-x-6 sm:gap-y-10 md:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
          {items.map((entry) => {
            const isShow = isTvEntry(entry);
            const title = entryPosterCard(entry).title;
            return (
              <div key={entryId(entry)} className="relative">
                <button
                  type="button"
                  aria-label={strings.collections.removeItem(title ?? entryId(entry))}
                  onClick={() =>
                    removeFromCollection.mutate({
                      collectionId: id,
                      ...(isShow ? { show_id: entry.show.id } : { media_item_id: entry.item.id }),
                    })
                  }
                  disabled={removeFromCollection.isPending}
                  className="absolute -right-2 -top-2 z-20 flex h-7 w-7 items-center justify-center rounded-full border border-outline-variant bg-surface-container-high text-on-surface shadow-lg transition-colors hover:bg-error hover:text-on-error disabled:pointer-events-none disabled:opacity-50"
                >
                  <X className="h-4 w-4" />
                </button>
                <PosterCard
                  item={entryPosterCard(entry)}
                  onClick={() =>
                    void navigate({
                      to: isShow ? "/show/$id" : "/item/$id",
                      params: { id: entryId(entry) },
                    })
                  }
                />
              </div>
            );
          })}
        </div>
      )}

      {hasMore && (
        <div className="mt-8 flex justify-center">
          <LoadMoreButton loading={isFetching} onLoadMore={loadMore} />
        </div>
      )}

      <Dialog
        open={deleteOpen}
        onOpenChange={setDeleteOpen}
        title={strings.collections.deleteCollectionTitle}
        description={strings.collections.deleteCollectionBody}
      >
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
