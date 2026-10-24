import { useEffect, useState } from "react";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { useCreateCollection } from "@/hooks/use-collections";
import { FIELD_INPUT_CLASSES } from "@/lib/constants";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

export interface CreateCollectionDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** Called with the new collection's id once the server confirms. */
  onCreated: (id: string) => void;
}

/** Create-collection modal — one name field, then the detail page. */
export function CreateCollectionDialog({ open, onOpenChange, onCreated }: CreateCollectionDialogProps) {
  const createCollection = useCreateCollection();
  const [name, setName] = useState("");

  // Fresh form per open: a stale name from a previous create must not
  // reappear when the dialog reopens.
  useEffect(() => {
    if (open) setName("");
  }, [open]);

  const invalid = name.trim().length === 0;

  async function submit() {
    if (invalid || createCollection.isPending) return;
    try {
      const created = await createCollection.mutateAsync(name.trim());
      onCreated(created.id);
    } catch {
      // createCollection.isError renders the inline note below.
    }
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange} title={strings.collections.createCollection}>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          void submit();
        }}
      >
        <label htmlFor="collection-name" className="block text-sm text-on-surface-variant">
          {strings.collections.nameLabel}
        </label>
        <input
          id="collection-name"
          type="text"
          value={name}
          onChange={(event) => setName(event.target.value)}
          placeholder={strings.collections.namePlaceholder}
          // eslint-disable-next-line jsx-a11y/no-autofocus -- dialog opens with the name field focused
        autoFocus
          className={cn(FIELD_INPUT_CLASSES, "mt-1 w-full")}
        />
        {createCollection.isError && (
          <p role="alert" className="mt-2 text-label-md text-error">
            {strings.collections.saveFailed}
          </p>
        )}
        <div className="mt-5 flex justify-end gap-3">
          <Button type="button" variant="ghost" onClick={() => onOpenChange(false)}>
            {strings.common.cancel}
          </Button>
          <Button type="submit" variant="accent" disabled={invalid || createCollection.isPending}>
            {strings.collections.createCollectionAction}
          </Button>
        </div>
      </form>
    </Dialog>
  );
}
