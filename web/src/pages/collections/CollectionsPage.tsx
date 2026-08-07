import { useNavigate } from "@tanstack/react-router";
import { Plus } from "lucide-react";
import { CollectionCard } from "@/components/collections/collection-card";
import { EmptyState } from "@/components/ui/empty-state";
import { useCollections } from "@/hooks/use-collections";
import { strings } from "@/lib/strings";

/** Collections grid — curated collections + smart playlists (08). */
export function CollectionsPage() {
  const navigate = useNavigate();
  const { data: collections = [] } = useCollections();

  if (collections.length === 0) {
    return (
      <EmptyState
        title={strings.collections.emptyTitle}
        body={strings.collections.emptyBody}
        action={
          <button
            type="button"
            onClick={() => void navigate({ to: "/collections/new" })}
            className="text-sm text-accent-sea-glass hover:text-accent-sea-glass/80"
          >
            {strings.collections.emptyAction}
          </button>
        }
      />
    );
  }

  return (
    <div className="py-4">
      <div className="mb-8 flex items-end justify-between border-b border-outline-variant/30 pb-4">
        <div>
          <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">{strings.collections.title}</h1>
          <p className="mt-2 text-numeral-data text-on-surface-variant">{strings.collections.count(collections.length)}</p>
        </div>
        <button
          type="button"
          onClick={() => void navigate({ to: "/collections/new" })}
          className="flex items-center gap-2 rounded-lg bg-accent-sea-glass px-4 py-2 text-label-md uppercase tracking-wider text-on-primary transition-colors hover:bg-accent-sea-glass/90"
        >
          <Plus className="h-4 w-4" aria-hidden="true" />
          {strings.collections.newPlaylist}
        </button>
      </div>

      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-3">
        {collections.map((collection) => (
          <CollectionCard
            key={collection.id}
            name={collection.name}
            itemCount={collection.items.length}
            type={collection.type}
            onClick={() => void navigate({ to: "/collections/$id", params: { id: collection.id } })}
          />
        ))}
      </div>
    </div>
  );
}
