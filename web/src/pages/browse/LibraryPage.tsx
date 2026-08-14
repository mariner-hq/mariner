import { useCallback, useState } from "react";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { DownloadDialog } from "@/components/downloads/download-dialog";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import { ItemActionMenu } from "@/components/media/item-action-menu";
import type { components } from "@/types/api";
import { type SortMode } from "@/lib/constants";
import { useDownloadOptions } from "@/hooks/use-downloads";
import { useLibraryContent, useProgressMap } from "@/hooks/use-items";
import { useLibraries } from "@/hooks/use-libraries";
import { strings } from "@/lib/strings";
import { LibrarySwitcher } from "./components/library-switcher";
import { LibraryToolbar } from "./components/library-toolbar";
import { LibraryGrid } from "./components/library-grid";

type ItemResponse = components["schemas"]["ItemResponse"];

export function LibraryPage() {
  const navigate = useNavigate();
  const search = useSearch({ from: "/auth-guard/shell/library" });
  const { library, sort, view } = search;
  const [downloadItem, setDownloadItem] = useState<ItemResponse | null>(null);
  const closeDownloadDialog = useCallback(() => setDownloadItem(null), []);

  const { data: libraries = [] } = useLibraries();
  const current = libraries.find((l) => l.id === library) ?? (libraries.length > 0 ? libraries[0] : undefined);
  const libraryId = current?.id ?? "";
  const { entries, total, hasMore, loadMore, isLoading, isError, refetch, view: contentView } =
    useLibraryContent(libraryId, sort);
  const { data: progressMap } = useProgressMap();
  const { data: downloadOptions } = useDownloadOptions();

  const isShows = contentView === "shows";

  function navigateSort(next: SortMode) {
    void navigate({ to: "/library", search: { library, sort: next, view } });
  }

  function navigateView(next: "grid" | "list") {
    void navigate({ to: "/library", search: { library, sort, view: next } });
  }

  function goToItem(id: string) {
    void navigate({ to: "/item/$id", params: { id } });
  }

  if (!current || (isLoading && entries.length === 0)) {
    return (
      <div className="grid grid-cols-2 gap-x-4 gap-y-8 py-4 sm:grid-cols-3 sm:gap-x-6 sm:gap-y-10 md:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
        {Array.from({ length: 10 }, (_, i) => (
          <Skeleton key={i} className="aspect-[2/3] w-full" />
        ))}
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

      {!isError && (
        <LibraryGrid
          entries={entries}
          progressMap={progressMap}
          view={view}
          onSelect={goToItem}
          onPlay={
            isShows
              ? undefined
              : (item) => void navigate({ to: "/player/$id", params: { id: item.id } })
          }
          menuContent={
            isShows
              ? undefined
              : (item) => (
                  <ItemActionMenu
                    item={item}
                    onPlay={() => void navigate({ to: "/player/$id", params: { id: item.id } })}
                    onAddToPlaylist={() => void navigate({ to: "/collections/new" })}
                    onDownload={() => setDownloadItem(item)}
                  />
                )
          }
        />
      )}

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
