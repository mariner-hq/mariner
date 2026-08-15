import { useCallback, useState } from "react";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { CollectionPickerDialog } from "@/components/collections/CollectionPickerDialog";
import { DownloadDialog } from "@/components/downloads/DownloadDialog";
import { Button } from "@/components/ui/Button";
import { PosterGridSkeleton } from "@/components/media/PosterGridSkeleton";
import { usePosterDefault } from "@/components/media/PosterHoverProvider";
import { ItemActionMenu } from "@/components/media/ItemActionMenu";
import type { components } from "@/types/api";
import { type SortMode } from "@/lib/constants";
import { useDownloadOptions } from "@/hooks/use-downloads";
import { useLibraryContent, useProgressMap } from "@/hooks/use-items";
import { useLibraries } from "@/hooks/use-libraries";
import { useStartScan } from "@/hooks/use-scan";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import { LibrarySwitcher } from "./components/LibrarySwitcher";
import { LibraryToolbar } from "./components/LibraryToolbar";
import { LibraryGrid } from "./components/LibraryGrid";

type ItemResponse = components["schemas"]["ItemResponse"];

export function LibraryPage() {
  const navigate = useNavigate();
  const search = useSearch({ from: "/auth-guard/shell/library" });
  const { library, sort, view } = search;
  const [downloadItem, setDownloadItem] = useState<ItemResponse | null>(null);
  const closeDownloadDialog = useCallback(() => setDownloadItem(null), []);
  const [pickerTarget, setPickerTarget] = useState<{ kind: "item" | "show"; id: string } | null>(null);

  const { data: libraries = [] } = useLibraries();
  const current = libraries.find((l) => l.id === library) ?? (libraries.length > 0 ? libraries[0] : undefined);
  const libraryId = current?.id ?? "";
  const { entries, total, hasMore, loadMore, isLoading, isError, refetch, view: contentView } =
    useLibraryContent(libraryId, sort);
  const progressMap = useProgressMap();
  const { data: downloadOptions } = useDownloadOptions();
  const startScan = useStartScan();
  const [scanError, setScanError] = useState<string | null>(null);

  const isShows = contentView === "shows";

  // The ambient backdrop echoes the first entry with art.
  usePosterDefault(entries.find((entry) => entry.poster_url)?.poster_url ?? null);

  function navigateSort(next: SortMode) {
    void navigate({ to: "/library", search: { library, sort: next, view } });
  }

  function navigateView(next: "grid" | "list") {
    void navigate({ to: "/library", search: { library, sort, view: next } });
  }

  function goToItem(id: string) {
    void navigate({ to: isShows ? "/show/$id" : "/item/$id", params: { id } });
  }

  function runScan() {
    setScanError(null);
    startScan.mutate(libraryId, {
      onError: (error) => setScanError(isApiError(error) ? error.message : strings.common.unknownError),
    });
  }

  if (!current || (isLoading && entries.length === 0)) {
    return (
      <div className="py-4">
        <div className="h-9 w-64 animate-pulse rounded bg-surface-container-high" />
        <div className="mt-4 h-8 w-80 animate-pulse rounded bg-surface-container-high" />
        <PosterGridSkeleton count={10} className="mt-8" />
      </div>
    );
  }

  return (
    <div className="py-4">
      <LibrarySwitcher libraries={libraries} activeId={current.id} sort={sort} view={view} />
      <LibraryToolbar
        name={current.name}
        countLabel={
          isShows ? strings.library.shows(total > 0 ? total : entries.length) : strings.library.items(total > 0 ? total : entries.length)
        }
        sort={sort}
        view={view}
        onSort={navigateSort}
        onView={navigateView}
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

      {!isError && (
        <LibraryGrid
          entries={entries}
          progressMap={progressMap}
          view={view}
          onSelect={goToItem}
          emptyAction={
            <Button variant="accent" disabled={startScan.isPending} onClick={runScan}>
              {strings.library.emptyAction}
            </Button>
          }
          onPlay={
            isShows
              ? undefined
              : (item) => void navigate({ to: "/player/$id", params: { id: item.id } })
          }
          menuContent={(entry) => {
            const isShow = "episode_count" in entry;
            return (
              <ItemActionMenu
                item={entry}
                onPlay={
                  isShow ? undefined : () => void navigate({ to: "/player/$id", params: { id: entry.id } })
                }
                onAddToCollection={() =>
                  setPickerTarget({ kind: isShow ? "show" : "item", id: entry.id })
                }
                onDownload={isShow ? undefined : () => setDownloadItem(entry)}
              />
            );
          }}
        />
      )}

      <CollectionPickerDialog
        open={pickerTarget !== null}
        onOpenChange={(open) => {
          if (!open) setPickerTarget(null);
        }}
        targetKind={pickerTarget?.kind ?? "item"}
        targetId={pickerTarget?.id ?? ""}
      />

      {hasMore && (
        <div className="mt-8 flex justify-center">
          <Button variant="outline" onClick={loadMore} disabled={isLoading}>
            {isLoading ? strings.library.loading : strings.library.loadMore}
          </Button>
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
