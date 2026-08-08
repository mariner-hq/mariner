import { asLibraryType, LIBRARY_TYPE_LABELS, LIBRARY_TYPES, type LibraryType } from "@/lib/constants";

/** Re-export the shared library-type vocabulary so setup imports stay local. */
export { LIBRARY_TYPE_LABELS, LIBRARY_TYPES, asLibraryType, type LibraryType };

/** A folder the admin chose to turn into a library; the type is a suggestion
 *  the user can change (P15.2). Detected folders carry probe metadata. */
export interface FolderDraft {
  path: string;
  type: LibraryType;
  /** Probe results — present for detected folders, absent for manual adds. */
  sizeBytes?: number;
  itemCount?: number;
}

/** Per-folder outcome of the create-library pass on wizard step 2. */
export type FolderCreateState =
  | { status: "pending" }
  | { status: "creating" }
  | { status: "created"; libraryId: string }
  | { status: "error"; message: string };
