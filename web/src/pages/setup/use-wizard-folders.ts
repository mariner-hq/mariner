import { useEffect, useState } from "react";
import { useCreateLibrary } from "@/hooks/use-libraries";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import {
  asLibraryType,
  type FolderCreateState,
  type FolderDraft,
  type LibraryType,
} from "@/pages/setup/library-types";
import type { components } from "@/types/api";

type LibraryResponse = components["schemas"]["LibraryResponse"];
type DetectedFolder = components["schemas"]["DetectedFolderResponse"];

/** Directory name of a path (wizard library names mirror the backend
 *  heuristic: name = the folder's basename). */
function basename(path: string): string {
  const trimmed = path.replace(/\/+$/, "");
  const last = trimmed.split("/").pop();
  return last && last.length > 0 ? last : trimmed;
}

export interface UseWizardFoldersResult {
  folders: FolderDraft[];
  states: Partial<Record<string, FolderCreateState>>;
  creating: boolean;
  addFolder: (path: string, type: LibraryType) => void;
  changeType: (path: string, type: LibraryType) => void;
  removeFolder: (path: string) => void;
  /** Create a library per not-yet-created folder, then report the created ids
   *  and whether every row resolved to "created" (failed rows stay visible
   *  with their server message inline; retry skips the already-created ones).
   *  The caller advances the wizard only when `allCreated` is true. */
  createPendingLibraries: () => Promise<{ createdIds: string[]; allCreated: boolean }>;
}

/** Wizard step-2 folder state: the working list seeded from the
 *  detect-folders probe, per-row creation state, and the batch create that
 *  runs on Continue. */
export function useWizardFolders(detectedFolders: DetectedFolder[]): UseWizardFoldersResult {
  const createLibrary = useCreateLibrary();
  const [folders, setFolders] = useState<FolderDraft[]>([]);
  const [states, setStates] = useState<Partial<Record<string, FolderCreateState>>>({});
  const [creating, setCreating] = useState(false);

  // Seed the working list from the real detect-folders probe once it lands
  // (detected folders are pre-added, type suggestion editable — P15.2).
  useEffect(() => {
    if (detectedFolders.length === 0) return;
    setFolders((current) =>
      current.length > 0
        ? current
        : detectedFolders.map((detected) => ({
            path: detected.path,
            type: asLibraryType(detected.type),
            sizeBytes: detected.size_bytes,
            itemCount: detected.item_count,
          })),
    );
  }, [detectedFolders]);

  function addFolder(path: string, type: LibraryType) {
    setFolders((current) =>
      current.some((draft) => draft.path === path) ? current : [...current, { path, type }],
    );
  }

  function changeType(path: string, type: LibraryType) {
    setFolders((current) => current.map((draft) => (draft.path === path ? { ...draft, type } : draft)));
  }

  function removeFolder(path: string) {
    setFolders((current) => current.filter((draft) => draft.path !== path));
  }

  async function createPendingLibraries(): Promise<{ createdIds: string[]; allCreated: boolean }> {
    const pending = folders.filter((draft) => states[draft.path]?.status !== "created");
    if (pending.length === 0) {
      return { createdIds: [], allCreated: true };
    }
    setCreating(true);
    setStates((current) => {
      const next = { ...current };
      pending.forEach((draft) => {
        next[draft.path] = { status: "creating" };
      });
      return next;
    });
    const results = await Promise.all(
      pending.map(
        async (
          draft,
        ): Promise<
          | { path: string; ok: true; library: LibraryResponse }
          | { path: string; ok: false; message: string }
        > => {
          try {
            const library = await createLibrary.mutateAsync({
              name: basename(draft.path),
              path: draft.path,
              type: draft.type,
            });
            return { path: draft.path, ok: true, library };
          } catch (error) {
            return { path: draft.path, ok: false, message: isApiError(error) ? error.message : strings.common.unknownError };
          }
        },
      ),
    );
    const nextStates: Partial<Record<string, FolderCreateState>> = { ...states };
    results.forEach((result) => {
      nextStates[result.path] = result.ok
        ? { status: "created", libraryId: result.library.id }
        : { status: "error", message: result.message };
    });
    setStates(nextStates);
    setCreating(false);
    const createdIds = results.filter((result) => result.ok).map((result) => result.library.id);
    const allCreated = folders.every((draft) => nextStates[draft.path]?.status === "created");
    return { createdIds, allCreated };
  }

  return { folders, states, creating, addFolder, changeType, removeFolder, createPendingLibraries };
}
