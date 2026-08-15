import { useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { Plus, Sparkles } from "lucide-react";
import { CollectionCard } from "@/components/collections/CollectionCard";
import { CreateCollectionDialog } from "@/components/collections/CreateCollectionDialog";
import { Button } from "@/components/ui/Button";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { useCollections } from "@/hooks/use-collections";
import { useSmartPlaylists } from "@/hooks/use-smart-playlists";
import { strings } from "@/lib/strings";

/** Collections grid — curated collections + smart playlists (08). */
export function CollectionsPage() {
  const navigate = useNavigate();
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

  const cards: { kind: "collection" | "smart"; id: string; name: string; itemCount?: number }[] = [
    ...collections.map((collection) => ({
      kind: "collection" as const,
      id: collection.id,
      name: collection.name,
      itemCount: collection.item_count,
    })),
    ...playlists.map((playlist) => ({ kind: "smart" as const, id: playlist.id, name: playlist.name })),
  ];
  const isPending = collectionsPending || playlistsPending;
  const isError = collectionsError || playlistsError;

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
            void navigate({ to: "/collections/$id", params: { id } });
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
        <div className="flex items-center gap-3">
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

      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-3">
        {cards.map((card) => (
          <CollectionCard
            key={card.id}
            name={card.name}
            itemCount={card.itemCount}
            kind={card.kind}
            onClick={() =>
              void navigate({
                to: card.kind === "collection" ? "/collections/$id" : "/smart-playlists/$id",
                params: { id: card.id },
              })
            }
          />
        ))}
      </div>

      <CreateCollectionDialog
        open={createOpen}
        onOpenChange={setCreateOpen}
        onCreated={(id) => {
          setCreateOpen(false);
          void navigate({ to: "/collections/$id", params: { id } });
        }}
      />
    </div>
  );
}
