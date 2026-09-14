import { useCallback, useState } from "react";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { Film } from "lucide-react";
import { CollectionPickerDialog } from "@/components/collections/CollectionPickerDialog";
import { DownloadDialog } from "@/components/downloads/DownloadDialog";
import { Button } from "@/components/ui/Button";
import { PosterGridSkeleton } from "@/components/media/PosterGridSkeleton";
import { usePosterDefault } from "@/components/media/PosterHoverProvider";
import { ItemActionMenu } from "@/components/media/ItemActionMenu";
import type { components } from "@/types/api";
import { type ViewMode } from "@/lib/constants";
import { useDownloadOptions } from "@/hooks/use-downloads";
import { useProgressMap } from "@/hooks/use-items";
import { useLibraries } from "@/hooks/use-libraries";
import { useStartScan } from "@/hooks/use-scan";
import { useCurrentUser } from "@/hooks/use-auth";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadMoreButton } from "@/components/ui/LoadMoreButton";
import {
  entryId,
  entryItem,
  entryPosterCard,
  entryRoute,
  isTvEntry,
  type LibraryItemResponse,
} from "@/lib/library-item";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import { BrowseToolbar } from "@/components/browse/BrowseToolbar";
import { useBrowseEntries } from "@/hooks/use-browse";
import { gridIsLoading, mergeBrowseState } from "@/lib/browse-search";
import { filterParams, type FilterParams } from "@/lib/browse-model";
import { LibrarySwitcher } from "./components/LibrarySwitcher";
import { LibraryGrid } from "./components/LibraryGrid";

type ItemResponse = components["schemas"]["ItemResponse"];

export function LibraryPage() {
  const navigate = useNavigate();
  const search = useSearch({ from: "/auth-guard/shell/library" });
  const { library, sort, view } = search;
  const filters = filterParams(search);
  const [downloadItem, setDownloadItem] = useState<ItemResponse | null>(null);
  const closeDownloadDialog = useCallback(() => setDownloadItem(null), []);
  const [pickerTarget, setPickerTarget] = useState<{ kind: "item" | "show"; id: string } | null>(null);

  const { data: user } = useCurrentUser();
  const {
    data: libraries = [],
    isLoading: librariesLoading,
    isError: librariesError,
    refetch: refetchLibraries,
  } = useLibraries();
  const current = libraries.find((l) => l.id === library) ?? (libraries.length > 0 ? libraries[0] : undefined);
  const libraryId = current?.id ?? "";
  const { items: entries, total, hasMore, loadMore, isLoading, isFetching, isError, refetch } =
    useBrowseEntries({ kind: "library", id: libraryId }, sort, filters);
  const progressMap = useProgressMap();
  const { data: downloadOptions } = useDownloadOptions();
  const startScan = useStartScan();
  const [scanError, setScanError] = useState<string | null>(null);

  // The ambient backdrop echoes the first entry with art.
  usePosterDefault(entries.map(entryPosterCard).find((entry) => entry.poster_url)?.poster_url ?? null);

  /** Navigate with the browse state merged over the current URL state. */
  function navigateBrowse(next: { sort?: string; filters?: FilterParams; view?: ViewMode }) {
    const merged = mergeBrowseState({ sort, view, filters }, next);
    void navigate({
      to: "/library",
      search: {
        library,
        sort: merged.sort,
        view: merged.view,
        ...merged.filters,
      },
    });
  }

  /** Route a tagged entry by kind — shows open their show page, playable
   *  items their item page. */
  function goToEntry(entry: LibraryItemResponse) {
    const route = entryRoute(entry);
    void navigate({ to: route.to, params: { id: route.id } });
  }

  function runScan() {
    setScanError(null);
    startScan.mutate(libraryId, {
      onError: (error) => setScanError(isApiError(error) ? error.message : strings.common.unknownError),
    });
  }

  const skeleton = (
    <div className="py-4">
      <div className="h-9 w-64 animate-pulse rounded bg-surface-container-high" />
      <div className="mt-4 h-8 w-80 animate-pulse rounded bg-surface-container-high" />
      <PosterGridSkeleton count={10} className="mt-8" />
    </div>
  );

  // The library list itself is still loading.
  if (librariesLoading && !current) {
    return skeleton;
  }

  // The list failed to load — never fall through to the empty state (which
  // would read as "no libraries" on a flaky network).
  if (librariesError) {
    return (
      <ErrorState
        role="status"
        title={strings.error.generic}
        action={
          <Button variant="outline" size="sm" onClick={() => void refetchLibraries()}>
            {strings.error.retry}
          </Button>
        }
      />
    );
  }

  // No accessible libraries — a standard account with no grants, or a server
  // without libraries. Role-aware empty state, HomePage parity: the skeleton
  // must never render forever for an empty list.
  if (!current) {
    const isAdmin = user?.is_admin === true;
    return (
      <EmptyState
        title={isAdmin ? strings.home.emptyTitle : strings.library.emptyNoLibrariesTitle}
        body={isAdmin ? strings.home.emptyBody : strings.library.emptyNoLibrariesBody}
        action={
          isAdmin ? (
            <Button variant="accent" onClick={() => void navigate({ to: "/setup" })}>
              {strings.home.emptyAction}
            </Button>
          ) : undefined
        }
      />
    );
  }

  // The selected library's content is still loading — a fresh fetch, a
  // refetch from a warm cache, or a just-arrived page that has not merged
  // into the accumulator yet (that merge runs in an effect after the query
  // resolves, so there is a render where the query is settled but the list is
  // still empty). Only a settled, genuinely-empty series may show the empty
  // state — never a flash of it while items may still land.
  // The grid's own loading state never replaces the page: tearing the toolbar
  // down would close an open filter popover mid-edit.
  const contentLoading = gridIsLoading(entries.length, { isLoading, isFetching, total });

  const countLabel =
    current.type === "tv"
      ? strings.library.shows(total > 0 ? total : entries.length)
      : strings.library.items(total > 0 ? total : entries.length);

  return (
    <div className="py-4">
      <LibrarySwitcher libraries={libraries} activeId={current.id} sort={sort} filters={filters} view={view} />
      <BrowseToolbar
        heading={
          <div>
            <h1 className="text-display-hero font-display-hero uppercase tracking-wider text-on-surface">
              {current.name}
            </h1>
            <p className="mt-2 flex items-center gap-2 text-numeral-data text-on-surface-variant">
              <Film className="h-4 w-4" aria-hidden="true" />
              {countLabel}
            </p>
          </div>
        }
        sort={sort}
        filters={filters}
        view={view}
        onSortChange={(next) => navigateBrowse({ sort: next })}
        onFiltersChange={(next) => navigateBrowse({ filters: next })}
        onViewChange={(next) => navigateBrowse({ view: next })}
      />

      {isError && (
        <div className="rounded-md border border-error/40 bg-error/10 p-4 text-center">
          <p className="text-sm text-error">{strings.error.generic}</p>
          <Button variant="outline" size="sm" className="mt-2" onClick={() => { void refetch(); }}>
            {strings.error.retry}
          </Button>
        </div>
      )}

      {scanError && (
        <div className="rounded-md border border-error/40 bg-error/10 p-4 text-center">
          <p className="text-sm text-error">{scanError}</p>
        </div>
      )}

      {!isError &&
        (contentLoading ? (
          <PosterGridSkeleton count={10} className="mt-0" />
        ) : (
          <LibraryGrid
            entries={entries}
            progressMap={progressMap}
            view={view}
            onSelect={goToEntry}
            emptyAction={
              <Button variant="accent" disabled={startScan.isPending} onClick={runScan}>
                {strings.library.emptyAction}
              </Button>
            }
            onPlay={(item) => void navigate({ to: "/player/$id", params: { id: item.id } })}
            menuContent={(entry) => {
              const show = isTvEntry(entry);
              const item = entryItem(entry);
              return (
                <ItemActionMenu
                  item={item ?? undefined}
                  isShow={show}
                  onPlay={
                    !show && item
                      ? () => void navigate({ to: "/player/$id", params: { id: item.id } })
                      : undefined
                  }
                  onAddToCollection={() =>
                    setPickerTarget({ kind: show ? "show" : "item", id: entryId(entry) })
                  }
                  onDownload={!show && item ? () => setDownloadItem(item) : undefined}
                />
              );
            }}
          />
        ))}

      <CollectionPickerDialog
        open={pickerTarget !== null}
        onOpenChange={(open) => {
          if (!open) setPickerTarget(null);
        }}
        targetKind={pickerTarget?.kind ?? "item"}
        targetId={pickerTarget?.id ?? ""}
      />

      {hasMore && !contentLoading && (
        <div className="mt-8 flex justify-center">
          <LoadMoreButton loading={isFetching} onLoadMore={loadMore} />
        </div>
      )}

      {downloadItem && (
        <DownloadDialog
          key={downloadItem.id}
          item={downloadItem}
          onClose={closeDownloadDialog}
          qualities={downloadOptions.qualities}
          devices={downloadOptions.devices}
        />
      )}
    </div>
  );
}
