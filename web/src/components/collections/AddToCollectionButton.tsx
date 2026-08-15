import { useState } from "react";
import { FolderPlus } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { CollectionPickerDialog } from "@/components/collections/CollectionPickerDialog";
import { strings } from "@/lib/strings";

export interface AddToCollectionButtonProps {
  /** The membership target: a media item (movie/music — never an episode) or
   *  a whole TV show. */
  targetKind: "item" | "show";
  targetId: string;
}

/** Hero-style "Add to collection" button + its picker dialog — the movie and
 *  show detail pages' affordance, styled like the favorite button. */
export function AddToCollectionButton({ targetKind, targetId }: AddToCollectionButtonProps) {
  const [open, setOpen] = useState(false);

  return (
    <>
      <Button variant="outline" className="gap-2" onClick={() => setOpen(true)}>
        <FolderPlus className="h-4 w-4" aria-hidden="true" />
        {strings.collections.addToCollection}
      </Button>
      <CollectionPickerDialog
        open={open}
        onOpenChange={setOpen}
        targetKind={targetKind}
        targetId={targetId}
      />
    </>
  );
}
