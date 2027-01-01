import { useState } from "react";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { useAddToCollection, useCollectionsContaining, useCreateCollection, useRemoveFromCollection } from "@/hooks/use-collections";
import { FIELD_INPUT_CLASSES } from "@/lib/constants";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

export interface CollectionPickerDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** The membership target: a media item (movie/music — never an episode) or
   *  a whole TV show. */
  targetKind: "item" | "show";
  targetId: string;
}

/** Add-to-collection picker: every collection with an Add/Remove toggle
 *  (membership from the `contains_*` probe), plus an inline create that adds it. */
export function CollectionPickerDialog({ open, onOpenChange, targetKind, targetId }: CollectionPickerDialogProps) {
  const { data: collections = [], isLoading, isError, refetch } = useCollectionsContaining(targetKind, targetId);
  const add = useAddToCollection();
  const remove = useRemoveFromCollection();
  const create = useCreateCollection();
  const [newName, setNewName] = useState("");

  const pending = create.isPending || add.isPending || remove.isPending;

  function clearFailures() {
    if (create.isError) create.reset();
    if (add.isError) add.reset();
    if (remove.isError) remove.reset();
  }

  const targetPayload = (collectionId: string) => ({
    collectionId,
    media_item_id: targetKind === "item" ? targetId : undefined,
    show_id: targetKind === "show" ? targetId : undefined,
  });

  async function createAndAdd() {
    const name = newName.trim();
    if (!name || pending) return;
    clearFailures();
    try {
      const created = await create.mutateAsync(name);
      setNewName("");
      await add.mutateAsync(targetPayload(created.id));
    } catch {
      // Creation and membership have separate outcomes; retry membership from the list.
    }
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange} title={strings.collections.addToCollection}>
      <div className="max-h-72 space-y-2 overflow-y-auto pe-1">
        {isError && (
          <div role="alert">
            {strings.error.generic}
            <Button variant="outline" onClick={() => void refetch()}>{strings.error.retry}</Button>
          </div>
        )}
        {isLoading ? (
          <div className="space-y-2">
            {Array.from({ length: 3 }, (_, index) => (
              <div key={index} className="h-12 animate-pulse rounded-lg bg-surface-container-high" />
            ))}
          </div>
        ) : collections.length === 0 && !isError ? (
          <EmptyState
            className="min-h-0 py-8"
            title={strings.collections.emptyTitle}
            body={strings.collections.emptyBody}
          />
        ) : (
          collections.map((collection) => {
            const contains = collection.contains_target === true;
            return (
              <div
                key={collection.id}
                className="flex items-center justify-between gap-3 rounded-lg border border-outline-variant/30 bg-surface-container px-4 py-3"
              >
                <div className="min-w-0">
                  <p className="truncate font-medium text-on-surface">{collection.name}</p>
                  <p className="text-label-md text-on-surface-variant">
                    {strings.collections.items(collection.item_count)}
                  </p>
                </div>
                <Button
                  variant={contains ? "outline" : "accent"}
                  size="sm"
                  disabled={pending}
                  onClick={() => {
                    clearFailures();
                    if (contains) {
                      remove.mutate(targetPayload(collection.id));
                    } else {
                      add.mutate(targetPayload(collection.id));
                    }
                  }}
                >
                  {contains ? strings.collections.remove : strings.collections.addTo}
                </Button>
              </div>
            );
          })
        )}
      </div>

      {(create.isError || add.isError || remove.isError) && (
        <p role="alert" className="text-error">{strings.error.generic}</p>
      )}
      <div className="mt-4 flex gap-2 border-t border-outline-variant/30 pt-4">
        <input
          type="text"
          value={newName}
          disabled={pending}
          onChange={(event) => setNewName(event.target.value)}
          placeholder={strings.collections.namePlaceholder}
          aria-label={strings.collections.nameLabel}
          className={cn(FIELD_INPUT_CLASSES, "min-w-0 flex-1")}
        />
        <Button
          variant="outline"
          // h-form-control matches FIELD_INPUT_CLASSES' natural height (py-2.5 + line-height + border).
          className="h-form-control"
          onClick={() => void createAndAdd()}
          disabled={!newName.trim() || pending}
        >
          {strings.collections.createCollectionAction}
        </Button>
      </div>
    </Dialog>
  );
}
