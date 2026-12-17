import { Check, HardDrive, Loader2, X } from "lucide-react";
import { formatBytes } from "@/lib/format";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import { SUPPORTED_LOCALES } from "@/lib/i18n/locales";
import {
  LIBRARY_TYPES,
  LIBRARY_TYPE_LABELS,
  type FolderCreateState,
  type FolderDraft,
  type LibraryType,
} from "./library-types";

/** Wizard step-2 folder list: path, type chips, create outcome, remove action. */
export function FolderDraftList({
  folders,
  states,
  creating,
  onRemove,
  onTypeChange,
  onLanguageChange,
}: {
  folders: FolderDraft[];
  states: Partial<Record<string, FolderCreateState>>;
  creating: boolean;
  onRemove: (path: string) => void;
  onTypeChange: (path: string, type: LibraryType) => void;
  onLanguageChange?: (path: string, language: string) => void;
}) {
  return (
    <div>
      <p className="text-label-md uppercase tracking-wider text-on-surface-variant">{strings.setup.detectedFolders}</p>
      <ul className="mt-2 space-y-2">
        {folders.map((draft) => {
          const state = states[draft.path] ?? { status: "pending" as const };
          return (
            <li key={draft.path} className="rounded-lg border border-outline-variant/30 bg-surface-container px-4 py-3">
              <div className="flex items-center gap-3">
                <HardDrive className="h-5 w-5 shrink-0 text-on-surface-variant" aria-hidden="true" />
                <span className="min-w-0 flex-1">
                  <span dir="ltr" className="block truncate text-sm font-medium text-on-surface">{draft.path}</span>
                  <span className="block text-xs text-on-surface-variant">
                    {draft.sizeBytes !== undefined
                      ? strings.setup.folderMeta(
                          LIBRARY_TYPE_LABELS[draft.type],
                          formatBytes(draft.sizeBytes),
                          strings.setup.itemsCount(draft.itemCount ?? 0),
                        )
                      : LIBRARY_TYPE_LABELS[draft.type]}
                  </span>
                </span>
                {state.status === "creating" && (
                  <Loader2 className="h-4 w-4 animate-spin text-accent-sea-glass" aria-hidden="true" />
                )}
                {state.status === "created" && <Check className="h-4 w-4 text-accent-sea-glass" aria-hidden="true" />}
                <button
                  type="button"
                  onClick={() => onRemove(draft.path)}
                  disabled={creating}
                  aria-label={`${strings.setup.removeFolder} ${draft.path}`}
                  className="rounded-full p-1 text-on-surface-variant transition-colors hover:bg-surface-container-high hover:text-on-surface disabled:opacity-40"
                >
                  <X className="h-4 w-4" aria-hidden="true" />
                </button>
              </div>

              <div role="group" aria-label={strings.setup.typeFor(draft.path)} className="mt-2 flex flex-wrap gap-1.5">
                {LIBRARY_TYPES.map((type) => (
                  <button
                    key={type}
                    type="button"
                    onClick={() => onTypeChange(draft.path, type)}
                    disabled={creating || state.status === "created"}
                    aria-pressed={draft.type === type}
                    className={cn(
                      "rounded-full border px-3 py-1 text-xs transition-colors",
                      draft.type === type
                        ? "border-accent-sea-glass bg-accent-sea-glass/15 text-accent-sea-glass"
                        : "border-outline-variant text-on-surface-variant hover:border-on-surface-variant",
                    )}
                  >
                    {LIBRARY_TYPE_LABELS[type]}
                  </button>
                ))}
              </div>

              {onLanguageChange !== undefined && (
                <div className="mt-2 flex items-center gap-2">
                  <label htmlFor={`folder-language-${draft.path}`} className="text-xs text-on-surface-variant">
                    {strings.admin.libraries.language}
                  </label>
                  <select
                    id={`folder-language-${draft.path}`}
                    aria-label={`${strings.admin.libraries.language}: ${draft.path}`}
                    value={draft.language ?? ""}
                    disabled={creating || state.status === "created"}
                    onChange={(event) => onLanguageChange(draft.path, event.target.value)}
                    className="rounded border border-outline-variant/30 bg-surface-container px-2 py-1 text-xs text-on-surface"
                  >
                    <option value="">{strings.admin.libraries.languageDefault}</option>
                    {SUPPORTED_LOCALES.map((locale) => (
                      <option key={locale.code} value={locale.code}>
                        {locale.nativeName}
                      </option>
                    ))}
                  </select>
                </div>
              )}

              {state.status === "error" && (
                <p role="alert" className="mt-2 flex items-center gap-1.5 text-xs text-error">
                  {strings.setup.addFailed(state.message)}
                </p>
              )}
            </li>
          );
        })}
      </ul>
    </div>
  );
}
