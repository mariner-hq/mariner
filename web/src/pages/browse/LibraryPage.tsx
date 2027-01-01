import { useCallback, useState } from "react";
import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { Film } from "lucide-react";
import { CollectionPickerDialog } from "@/components/collections/CollectionPickerDialog";
import { DownloadDialog } from "@/components/downloads/DownloadDialog";
import { Button } from "@/components/ui/Button";
import { PosterGridSkeleton } from "@/components/media/PosterGridSkeleton";
import { usePosterDefault } from "@/components/media/PosterHoverProvider";
import { ItemActionMenu } from "@/components/media/ItemActionMenu";
import type { components } from "@/types/api";
import { type ViewMode } from "@/lib/constants";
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
import { apiErrorMessage, isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import { surfaces } from "@/lib/surfaces";
import { BrowseToolbar } from "@/components/browse/BrowseToolbar";
import { useBrowseEntries } from "@/hooks/use-browse";
import { gridIsLoading, mergeBrowseState } from "@/lib/browse-search";
import { filterParams, type FilterParams } from "@/lib/browse-model";
import { LibrarySwitcher } from "./components/LibrarySwitcher";
import { LibraryGrid } from "./components/LibraryGrid";

type ItemSummaryResponse = components["schemas"]["ItemSummaryResponse"];

export function LibraryPage() {
  const navigate = useNavigate();
  const search = useSearch({ from: "/auth-guard/shell/library" });
  const { library, sort, view } = search;
  const section = "section" in search && (search.section === "movie" || search.section === "tv") ? search.section : undefined;
  const filters = filterParams(search);
  const [downloadItem, setDownloadItem] = useState<ItemSummaryResponse | null>(null);
  const closeDownloadDialog = useCallback(() => setDownloadItem(null), []);
  const [pickerTarget, setPickerTarget] = useState<{ kind: "item" | "show"; id: string } | null>(null);

  const { data: user } = useCurrentUser();
  const {
    data: available = [],
    isLoading: librariesLoading,
    isError: librariesError,
    refetch: refetchLibraries,
  } = useLibraries();
  const libraries = available.filter(({ type }) => section ? type === section : surfaces.music || type !== "music");
  const current = libraries.find((l) => l.id === library) ?? libraries.at(0);
  const libraryId = current?.id ?? "";
  const { items: entries, total, hasMore, loadMore, recovery, isLoading, isFetching, isError, refetch } =
    useBrowseEntries(section && current ? { kind: "all" } : { kind: "library", id: libraryId },
      sort, section ? { ...filters, kind_in: section } : filters);
  const progressMap = useProgressMap();
  const startScan = useStartScan();
  const [scanError, setScanError] = useState<string | null>(null);

  // The ambient backdrop echoes the first entry with art.
  usePosterDefault(entries.map(entryPosterCard).find((entry) => entry.poster_url)?.poster_url ?? null);

  function navigateBrowse(next: { sort?: string; filters?: FilterParams; view?: ViewMode }) {
    const merged = mergeBrowseState({ sort, view, filters }, next);
    void navigate({
      to: "/library",
      search: {
        library,
        ...(section && { section }),
        sort: merged.sort,
        view: merged.view,
        ...merged.filters,
      },
    });
  }

  /** Route a tagged entry by kind — shows to their show page, items to their item page. */
  function goToEntry(entry: LibraryItemResponse) {
    const route = entryRoute(entry);
    void navigate({ to: route.to, params: { id: route.id } });
  }

  function runScan() {
    setScanError(null);
    startScan.mutate(libraryId, {
      onError: (error) => setScanError(isApiError(error) ? apiErrorMessage(error) : strings.common.unknownError),
    });
  }

  const skeleton = (
    <div className="py-4">
      <div className="h-9 w-64 animate-pulse rounded bg-surface-container-high" />
      <div className="mt-4 h-8 w-80 animate-pulse rounded bg-surface-container-high" />
      <PosterGridSkeleton count={10} className="mt-8" />
    </div>
  );

  if (librariesLoading && !current) {
    return skeleton;
  }

  // The list failed to load — never fall through to the empty state, which would
  // read as "no libraries" on a flaky network.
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

  // No accessible libraries — a standard account with no grants, or a server with
  // none. Role-aware empty state (HomePage parity); the skeleton must not hang.
  if (!current) {
    const isAdmin = user?.is_admin === true;
    return (
      <EmptyState
        pageTitle={section ? strings.libraryTypes[section] : strings.shell.nav.libraries}
        title={isAdmin ? strings.home.emptyTitle : strings.library.emptyNoLibrariesTitle}
        body={isAdmin ? strings.home.emptyBody : strings.library.emptyNoLibrariesBody}
        action={
          isAdmin ? (
            <Button variant="accent" onClick={() => void navigate({ to: "/admin/libraries" })}>
              {strings.home.emptyAction}
            </Button>
          ) : undefined
        }
      />
    );
  }

  // Only a settled, genuinely-empty series may show the empty state — a
  // just-arrived page merges into the accumulator in an effect, so there is a
  // render where the query is settled but the list is empty. The grid's loading
  // state never replaces the page: that would close an open filter popover.
  const contentLoading = gridIsLoading(entries.length, { isLoading, isFetching, total });

  const countLabel =
    current.type === "tv"
      ? strings.library.shows(total > 0 ? total : entries.length)
      : strings.library.items(total > 0 ? total : entries.length);

  return (
    <div className="py-4">
      {!section && <LibrarySwitcher libraries={libraries} activeId={current.id} sort={sort} filters={filters} view={view} />}
      <BrowseToolbar
        section={section}
        heading={
          <div>
            <h1 className="browse-title text-on-surface">
              {section ? strings.libraryTypes[section] : current.name}
            </h1>
            <p className="mt-2 flex items-center gap-2 text-numeral-data text-on-surface-variant">
              <Film className="h-4 w-4" aria-hidden="true" />
              {countLabel}
              {section && (
                <Link to="/library" search={{ library: "", sort, view }} className="ms-2 underline underline-offset-4 hover:text-on-surface">
                  {strings.shell.nav.libraries}
                </Link>
              )}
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
              (!section || (libraries.length === 1 && user?.is_admin)) && <Button variant="accent" disabled={startScan.isPending} onClick={runScan}>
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
          <LoadMoreButton recovery={recovery} loading={isFetching} onLoadMore={loadMore} />
        </div>
      )}

      {downloadItem && (
        <DownloadDialog
          key={downloadItem.id}
          item={downloadItem}
          onClose={closeDownloadDialog}
        />
      )}
    </div>
  );
}
