import { useCallback, useState } from "react";
import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { ChevronDown, Film, Grid2x2, List, SortAsc } from "lucide-react";
import { DownloadDialog } from "@/components/downloads/download-dialog";
import { ItemActionMenu } from "@/components/media/item-action-menu";
import { PosterCard } from "@/components/media/poster-card";
import { ArtImage } from "@/components/ui/art-image";
import { Badge } from "@/components/ui/badge";
import { EmptyState } from "@/components/ui/empty-state";
import { Button } from "@/components/ui/button";
import { Skeleton } from "@/components/ui/skeleton";
import type { components } from "@/types/api";
import { cn } from "@/lib/utils";
import { SORT_MODES, type SortMode } from "@/lib/constants";
import { useDownloadOptions } from "@/hooks/use-downloads";
import { useItemsForLibrary, useProgressMap } from "@/hooks/use-items";
import { useLibrary, useLibraries } from "@/hooks/use-libraries";
import { strings } from "@/lib/strings";

type ItemResponse = components["schemas"]["ItemResponse"];

const SORT_LABELS: Record<SortMode, string> = {
  recent: strings.library.recentlyAdded,
  title: strings.library.title,
  year: strings.library.year,
};

export function LibraryPage() {
  const navigate = useNavigate();
  // Sort + view live in the URL (ADR-033 §2) — deep-linkable and shareable.
  // `?? default` guards against routers that don't validate the params (tests).
  const search = useSearch({ from: "/auth-guard/shell/library" });
  const library = search.library;
  // validateSearch guarantees sort/view (the test harness mirrors it).
  const sort: SortMode = search.sort;
  const view: "grid" | "list" = search.view;
  const [downloadItem, setDownloadItem] = useState<ItemResponse | null>(null);
  // Stable so DownloadDialog's completion timer doesn't restart on re-render.
  const closeDownloadDialog = useCallback(() => setDownloadItem(null), []);

  const { data: libraries = [] } = useLibraries();
  const { data: libraryData } = useLibrary(library);
  // The route defaults the search param to "" (= first library). While the
  // query loads — or when no libraries exist yet — `libraries[0]` is
  // undefined at runtime even though indexing types it non-nullish (no
  // noUncheckedIndexedAccess), and TS narrows a const initializer that it
  // *thinks* is non-nullish. Making the fallback explicitly undefined keeps
  // the union honest so the loading guard below is real (ADR-047).
  const current =
    libraryData ?? (libraries.length > 0 ? libraries[0] : undefined);
  const { data: items = [] } = useItemsForLibrary(current?.id ?? "", sort);
  const { data: progressMap } = useProgressMap();
  const { data: downloadOptions } = useDownloadOptions();

  function goToItem(id: string) {
    void navigate({ to: "/item/$id", params: { id } });
  }

  function cycleSort() {
    const next: SortMode = SORT_MODES[(SORT_MODES.indexOf(sort) + 1) % SORT_MODES.length];
    void navigate({ to: "/library", search: { library, sort: next, view } });
  }

  function setView(next: "grid" | "list") {
    void navigate({ to: "/library", search: { library, sort, view: next } });
  }

  if (!current) {
    // Libraries still loading (ADR-047: no crash on undefined data).
    return (
      <div className="grid grid-cols-2 gap-x-4 gap-y-8 py-4 sm:grid-cols-3 sm:gap-x-6 sm:gap-y-10 md:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
        {Array.from({ length: 10 }, (_, index) => (
          <Skeleton key={index} className="aspect-[2/3] w-full" />
        ))}
      </div>
    );
  }

  return (
    <div className="py-4">
      {/* Library switcher */}
      <div className="mb-6 flex flex-wrap gap-2">
        {libraries.map((lib) => {
          const active = lib.id === current.id;
          return (
            <Link
              key={lib.id}
              to="/library"
              search={{ library: lib.id, sort, view }}
              className={cn(
                "rounded-full border px-4 py-1.5 text-label-md transition-colors",
                active
                  ? "border-accent-sea-glass bg-accent-sea-glass/15 text-accent-sea-glass"
                  : "border-outline-variant text-on-surface-variant hover:text-on-surface",
              )}
            >
              {lib.name}
            </Link>
          );
        })}
      </div>

      {/* Header + toolbar */}
      <div className="mb-8 flex flex-col justify-between gap-4 border-b border-outline-variant/30 pb-4 sm:flex-row sm:items-end">
        <div>
          <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">{current.name}</h1>
          <p className="mt-2 flex items-center gap-2 text-numeral-data text-on-surface-variant">
            <Film className="h-4 w-4" aria-hidden="true" />
            {strings.library.items(items.length)}
          </p>
        </div>
        <div className="flex items-center gap-3 self-start sm:self-end">
          <Button
            variant="outline"
            size="sm"
            onClick={cycleSort}
            className="gap-2"
          >
            <SortAsc className="h-4 w-4" aria-hidden="true" />
            {SORT_LABELS[sort]}
            <ChevronDown className="h-4 w-4" aria-hidden="true" />
          </Button>
          <div className="flex rounded-lg border border-outline-variant bg-surface-container-high p-1">
            <button
              type="button"
              aria-label={strings.library.gridView}
              onClick={() => setView("grid")}
              className={cn(
                "rounded-md p-1.5 transition-colors",
                view === "grid" ? "bg-secondary-container text-accent-sea-glass" : "text-on-surface-variant hover:text-on-surface",
              )}
            >
              <Grid2x2 className="h-4 w-4" />
            </button>
            <button
              type="button"
              aria-label={strings.library.listView}
              onClick={() => setView("list")}
              className={cn(
                "rounded-md p-1.5 transition-colors",
                view === "list" ? "bg-secondary-container text-accent-sea-glass" : "text-on-surface-variant hover:text-on-surface",
              )}
            >
              <List className="h-4 w-4" />
            </button>
          </div>
        </div>
      </div>

      {items.length === 0 ? (
        <EmptyState
          title={strings.library.emptyTitle}
          body={strings.library.emptyBody}
          action={<Button variant="accent">{strings.library.emptyAction}</Button>}
        />
      ) : view === "grid" ? (
        <div className="grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 sm:gap-x-6 sm:gap-y-10 md:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
          {items.map((item) => (
            <PosterCard
              key={item.id}
              item={item}
              progress={progressMap[item.id]}
              onClick={() => goToItem(item.id)}
              onPlay={() => void navigate({ to: "/player/$id", params: { id: item.id } })}
              menuContent={
                <ItemActionMenu
                  item={item}
                  onPlay={() => void navigate({ to: "/player/$id", params: { id: item.id } })}
                  onAddToPlaylist={() => void navigate({ to: "/collections/new" })}
                  onDownload={() => setDownloadItem(item)}
                />
              }
            />
          ))}
        </div>
      ) : (
        <ul className="divide-y divide-outline-variant/20">
          {items.map((item) => (
            <li key={item.id}>
              <button
                type="button"
                onClick={() => goToItem(item.id)}
                className="flex w-full items-center gap-4 rounded-lg px-2 py-3 text-left transition-colors hover:bg-surface-container"
              >
                <ArtImage
                  src={item.poster_url}
                  alt=""
                  className="h-20 w-14 shrink-0 rounded-md border border-outline-variant/20 bg-surface-container object-cover"
                />
                <div className="min-w-0 flex-1">
                  <p className="truncate font-medium text-on-surface">{item.title}</p>
                  <p className="mt-0.5 text-label-md text-on-surface-variant">
                    {[item.year, item.runtime ? strings.detail.runtime(item.runtime) : null]
                      .filter(Boolean)
                      .join(" · ")}
                  </p>
                </div>
                <div className="hidden gap-2 sm:flex">
                  {item.genres.slice(0, 2).map((genre) => (
                    <Badge key={genre.id} variant="muted">
                      {genre.name}
                    </Badge>
                  ))}
                </div>
              </button>
            </li>
          ))}
        </ul>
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
