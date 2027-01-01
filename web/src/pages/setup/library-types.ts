import { asLibraryType, LIBRARY_TYPE_LABELS, LIBRARY_TYPES, type LibraryType } from "@/lib/constants";

export { LIBRARY_TYPE_LABELS, LIBRARY_TYPES, asLibraryType, type LibraryType };

/** A folder to turn into a library; the type is only a suggestion. Detected
 *  folders carry probe metadata. */
export interface FolderDraft {
  path: string;
  type: LibraryType;
  language?: string;
  sizeBytes?: number;
  itemCount?: number;
}

export type FolderCreateState =
  | { status: "pending" }
  | { status: "creating" }
  | { status: "created"; libraryId: string; name: string }
  | { status: "error"; message: string };
