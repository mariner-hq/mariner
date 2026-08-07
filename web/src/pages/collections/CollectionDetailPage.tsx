import { useEffect, useState } from "react";
import { Link, useNavigate, useParams } from "@tanstack/react-router";
import { ChevronRight, X } from "lucide-react";
import { PosterCard } from "@/components/media/poster-card";
import { EmptyState } from "@/components/ui/empty-state";
import { Switch } from "@/components/ui/switch";
import { useCollection, useCollectionItems } from "@/hooks/use-collections";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

/** Collection detail — item grid with an edit-mode toggle (08). */
export function CollectionDetailPage() {
  const { id } = useParams({ from: "/auth-guard/shell/collections/$id" });
  const navigate = useNavigate();
  const [editMode, setEditMode] = useState(false);
  const [removedIds, setRemovedIds] = useState<string[]>([]);

  // The route is reused across collections (/collections/A → /collections/B):
  // reset the local edits so removals never leak into the next collection.
  useEffect(() => {
    setEditMode(false);
    setRemovedIds([]);
  }, [id]);

  const { data: collection } = useCollection(id);
  const { data: collectionItems } = useCollectionItems(id);
  const items = collectionItems.filter((item) => !removedIds.includes(item.id));

  if (!collection) {
    return <EmptyState title={strings.detail.notFound} body={strings.detail.notFoundBody} />;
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

      <div className="mb-8 mt-4 flex flex-col justify-between gap-4 border-b border-outline-variant/30 pb-4 sm:flex-row sm:items-end">
        <div>
          <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">{collection.name}</h1>
          <p className="mt-2 text-numeral-data text-on-surface-variant">{strings.library.items(items.length)}</p>
        </div>
        <div className="flex items-center gap-3 self-start sm:self-end">
          {/* aria-hidden: the Switch's label already carries the name. */}
          <span aria-hidden="true" className="text-sm text-on-surface">{strings.collections.editMode}</span>
          <Switch checked={editMode} onCheckedChange={setEditMode} label={strings.collections.editMode} />
        </div>
      </div>

      <div className="grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 sm:gap-x-6 sm:gap-y-10 md:grid-cols-4 xl:grid-cols-5 2xl:grid-cols-6">
        {items.map((item) => (
          <div key={item.id} className="relative">
            {editMode && (
              <button
                type="button"
                aria-label={strings.collections.removeItem(item.title ?? item.id)}
                onClick={() => setRemovedIds((value) => [...value, item.id])}
                className="absolute -right-2 -top-2 z-20 flex h-7 w-7 items-center justify-center rounded-full border border-outline-variant bg-surface-container-high text-on-surface shadow-lg transition-colors hover:bg-error hover:text-on-error"
              >
                <X className="h-4 w-4" />
              </button>
            )}
            <PosterCard
              item={item}
              className={cn(editMode && "opacity-80")}
              onClick={() => void navigate({ to: "/item/$id", params: { id: item.id } })}
            />
          </div>
        ))}
      </div>
    </div>
  );
}
