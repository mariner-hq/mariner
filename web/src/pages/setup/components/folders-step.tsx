import { useState } from "react";
import { FolderPlus } from "lucide-react";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import { FIELD_INPUT_CLASSES as inputClasses } from "@/lib/constants";
import { FolderDraftList } from "@/pages/setup/folder-draft-list";
import {
  LIBRARY_TYPES,
  LIBRARY_TYPE_LABELS,
  type FolderCreateState,
  type FolderDraft,
  type LibraryType,
} from "@/pages/setup/library-types";

interface FoldersStepProps {
  /** The working folder list (seeded from detected folders, extended by manual adds). */
  folders: FolderDraft[];
  /** Per-folder outcome of the create-library pass. */
  states: Partial<Record<string, FolderCreateState>>;
  /** True while library-creation requests are in flight. */
  creating: boolean;
  onAdd: (path: string, type: LibraryType) => void;
  onRemove: (path: string) => void;
  onTypeChange: (path: string, type: LibraryType) => void;
  onContinue: () => void;
}

/**
 * Wizard step 2 (P15.2/P11.2): folder input with a type chip row, the
 * detected-and-manual folder list, and the Continue action (MAR-101).
 *
 * Owns the ephemeral input state (`folder` + `folderType`); delegates
 * the persisted list and creation orchestration to the parent wizard.
 */
export function FoldersStep({
  folders,
  states,
  creating,
  onAdd,
  onRemove,
  onTypeChange,
  onContinue,
}: FoldersStepProps) {
  const [folder, setFolder] = useState("");
  const [folderType, setFolderType] = useState<LibraryType>("movie");

  function handleAdd() {
    const path = folder.trim();
    if (!path) return;
    onAdd(path, folderType);
    setFolder("");
  }

  return (
    <div className="mt-8 space-y-5">
      <h1 className="text-headline-md font-headline-md text-on-surface">{strings.setup.addFolders}</h1>
      <div className="space-y-2">
        <div className="flex gap-2">
          <input
            value={folder}
            onChange={(event) => setFolder(event.target.value)}
            placeholder={strings.setup.folderPlaceholder}
            aria-label={strings.setup.folderPath}
            className={inputClasses}
          />
          <Button variant="accent" className="gap-2" onClick={handleAdd} disabled={!folder.trim()}>
            <FolderPlus className="h-4 w-4" aria-hidden="true" />
            {strings.setup.addFolder}
          </Button>
        </div>
        <div role="group" aria-label={strings.setup.typeForNew} className="flex gap-1.5">
          {LIBRARY_TYPES.map((type) => (
            <button
              key={type}
              type="button"
              onClick={() => setFolderType(type)}
              aria-pressed={folderType === type}
              className={cn(
                "rounded-full border px-3 py-1 text-xs transition-colors",
                folderType === type
                  ? "border-accent-sea-glass bg-accent-sea-glass/15 text-accent-sea-glass"
                  : "border-outline-variant text-on-surface-variant hover:border-on-surface-variant",
              )}
            >
              {LIBRARY_TYPE_LABELS[type]}
            </button>
          ))}
        </div>
      </div>
      <FolderDraftList
        folders={folders}
        states={states}
        creating={creating}
        onRemove={onRemove}
        onTypeChange={onTypeChange}
      />
      <Button variant="accent" className="w-full" onClick={onContinue} disabled={creating}>
        {creating ? strings.setup.creatingLibrary : strings.setup.continue}
      </Button>
    </div>
  );
}
