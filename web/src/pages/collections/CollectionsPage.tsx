import { SortMenu } from "@/components/browse/SortMenu";
import { DEFAULT_BROWSE_SEARCH } from "@/lib/browse-search";
import { useState } from "react";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { Plus, Sparkles } from "lucide-react";
import { CollectionCard } from "@/components/collections/CollectionCard";
import { CreateCollectionDialog } from "@/components/collections/CreateCollectionDialog";
import { Button } from "@/components/ui/Button";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { ViewToggle } from "@/components/browse/ViewToggle";
import { VIEW_OPTIONS } from "@/components/browse/browse-options";
import { useCollections } from "@/hooks/use-collections";
import { useSmartPlaylists } from "@/hooks/use-smart-playlists";
import { strings } from "@/lib/strings";
import {
  COLLECTION_SORT_OPTIONS,
  collectionSortFieldLabel,
  isCollectionSortField,
  parseCollectionSort,
} from "./collection-sort";

interface CollectionCardData {
  kind: "collection" | "smart";
  id: string;
  name: string;
  itemCount?: number;
}

/** Client-side card order — collections have no backend query. */
function sortCards(cards: CollectionCardData[], sort: string): CollectionCardData[] {
  const primary = parseCollectionSort(sort);
  const direction = primary.direction === "desc" ? -1 : 1;
  return [...cards].sort((a, b) => {
    if (primary.field === "count") {
      return ((a.itemCount ?? 0) - (b.itemCount ?? 0)) * direction;
    }
    return a.name.localeCompare(b.name) * direction;
  });
}

/** Collections grid — curated collections + smart playlists (08). */
export function CollectionsPage() {
  const navigate = useNavigate();
  const search = useSearch({ from: "/auth-guard/shell/collections" });
  const { sort, view } = search;
  const [createOpen, setCreateOpen] = useState(false);
  const {
    data: collections = [],
    isPending: collectionsPending,
    isError: collectionsError,
    refetch: refetchCollections,
  } = useCollections();
  const {
    data: playlists = [],
    isPending: playlistsPending,
    isError: playlistsError,
    refetch: refetchPlaylists,
  } = useSmartPlaylists();

  const cards: CollectionCardData[] = [
    ...collections.map((collection) => ({
      kind: "collection" as const,
      id: collection.id,
      name: collection.name,
      itemCount: collection.item_count,
    })),
    ...playlists.map((playlist) => ({ kind: "smart" as const, id: playlist.id, name: playlist.name })),
  ];
  const orderedCards = sortCards(cards, sort);
  const isPending = collectionsPending || playlistsPending;
  const isError = collectionsError || playlistsError;

  function navigateBrowse(next: { sort?: string; view?: "grid" | "list" }) {
    void navigate({ to: "/collections", search: { sort, view, ...next } });
  }

  if (isPending) {
    return (
      <div className="py-4">
        <div className="mb-8 h-10 w-48 animate-pulse rounded bg-surface-container-high" />
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-3">
          {Array.from({ length: 6 }, (_, index) => (
            <div key={index} className="h-40 animate-pulse rounded-xl bg-surface-container-high" />
          ))}
        </div>
      </div>
    );
  }

  if (isError) {
    return (
      <ErrorState
        title={strings.error.generic}
        action={
          <Button
            variant="outline"
            onClick={() => {
              void refetchCollections();
              void refetchPlaylists();
            }}
          >
            {strings.error.retry}
          </Button>
        }
      />
    );
  }

  if (cards.length === 0) {
    return (
      <>
        <EmptyState
          title={strings.collections.emptyTitle}
          body={strings.collections.emptyBody}
          action={
            <div className="flex flex-wrap items-center justify-center gap-3">
              <Button variant="accent" onClick={() => setCreateOpen(true)}>
                <Plus className="h-4 w-4" aria-hidden="true" />
                {strings.collections.createCollection}
              </Button>
              <Button variant="outline" onClick={() => void navigate({ to: "/collections/new" })}>
                <Sparkles className="h-4 w-4" aria-hidden="true" />
                {strings.collections.newPlaylist}
              </Button>
            </div>
          }
        />
        <CreateCollectionDialog
          open={createOpen}
          onOpenChange={setCreateOpen}
          onCreated={(id) => {
            setCreateOpen(false);
            void navigate({ to: "/collections/$id", params: { id }, search: DEFAULT_BROWSE_SEARCH });
          }}
        />
      </>
    );
  }

  return (
    <div className="py-4">
      <div className="mb-8 flex flex-wrap items-end justify-between gap-3 border-b border-outline-variant/30 pb-4">
        <div>
          <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">{strings.collections.title}</h1>
          <p className="mt-2 text-numeral-data text-on-surface-variant">{strings.collections.count(cards.length)}</p>
        </div>
        <div className="flex flex-wrap items-center gap-3">
          <SortMenu
            value={sort}
            onChange={(next) => navigateBrowse({ sort: next })}
            fields={COLLECTION_SORT_OPTIONS}
            isField={isCollectionSortField}
            fieldLabel={collectionSortFieldLabel}
            defaultField="name"
            tiebreakerField="count"
            label={strings.library.sortBy}
          />
          <ViewToggle
            label={strings.library.viewMode}
            value={view}
            options={VIEW_OPTIONS}
            onChange={(next) => navigateBrowse({ view: next })}
          />
          <button
            type="button"
            onClick={() => void navigate({ to: "/collections/new" })}
            className="flex items-center gap-2 rounded-lg border border-outline-variant px-4 py-2 text-label-md uppercase tracking-wider text-on-surface transition-colors hover:bg-surface-container"
          >
            <Sparkles className="h-4 w-4" aria-hidden="true" />
            {strings.collections.newPlaylist}
          </button>
          <button
            type="button"
            onClick={() => setCreateOpen(true)}
            className="flex items-center gap-2 rounded-lg bg-accent-sea-glass px-4 py-2 text-label-md uppercase tracking-wider text-on-primary transition-colors hover:bg-accent-sea-glass/90"
          >
            <Plus className="h-4 w-4" aria-hidden="true" />
            {strings.collections.createCollection}
          </button>
        </div>
      </div>

      {view === "list" ? (
        <ul className="divide-y divide-outline-variant/20">
          {orderedCards.map((card) => (
            <li key={card.id}>
              <button
                type="button"
                onClick={() =>
                  void navigate({
                    to: card.kind === "collection" ? "/collections/$id" : "/smart-playlists/$id",
                    params: { id: card.id },
                    search: DEFAULT_BROWSE_SEARCH,
                  })
                }
                className="flex w-full items-center justify-between gap-4 rounded-lg px-2 py-3 text-left transition-colors hover:bg-surface-container"
              >
                <span className="truncate font-medium text-on-surface">{card.name}</span>
                <span className="shrink-0 text-label-md text-on-surface-variant">
                  {card.kind === "smart"
                    ? strings.collections.smart
                    : strings.collections.items(card.itemCount ?? 0)}
                </span>
              </button>
            </li>
          ))}
        </ul>
      ) : (
        <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-3">
          {orderedCards.map((card) => (
            <CollectionCard
              key={card.id}
              name={card.name}
              itemCount={card.itemCount}
              kind={card.kind}
              onClick={() =>
                void navigate({
                  to: card.kind === "collection" ? "/collections/$id" : "/smart-playlists/$id",
                  params: { id: card.id },
                  search: DEFAULT_BROWSE_SEARCH,
                })
              }
            />
          ))}
        </div>
      )}

      <CreateCollectionDialog
        open={createOpen}
        onOpenChange={setCreateOpen}
        onCreated={(id) => {
          setCreateOpen(false);
          void navigate({ to: "/collections/$id", params: { id }, search: DEFAULT_BROWSE_SEARCH });
        }}
      />
    </div>
  );
}
