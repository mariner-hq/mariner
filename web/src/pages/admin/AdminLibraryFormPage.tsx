import { useEffect, useState, type FormEvent } from "react";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { FolderOpen, HardDrive, RefreshCw } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { useCreateLibrary, useDetectedFolders, useLibrary, useUpdateLibrary } from "@/hooks/use-libraries";
import { apiErrorMessage, isApiError } from "@/lib/api";
import { FIELD_INPUT_CLASSES as adminInputClasses } from "@/lib/constants";
import { LIBRARY_TYPES, LIBRARY_TYPE_LABELS, asLibraryType, type LibraryType } from "@/lib/constants";
import { formatBytes } from "@/lib/format";
import { SUPPORTED_LOCALES } from "@/lib/i18n/locales";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type LibraryResponse = components["schemas"]["LibraryResponse"];

/** Add / edit library modal overlay. The route stays deep-linkable:
 *  `/admin/libraries/new?library={id}` opens it. */
export function AdminLibraryFormPage() {
  const { library } = useSearch({ from: "/auth-guard/shell/admin/libraries/new" });
  const { data: existing } = useLibrary(library ?? "");
  // Keyed by the search param: one route serves add and edit, so local state must reset.
  return <LibraryForm key={library ?? "new"} existing={existing} editMode={library !== undefined} />;
}

function LibraryForm({ existing, editMode }: { existing: LibraryResponse | undefined; editMode: boolean }) {
  const navigate = useNavigate();
  const [name, setName] = useState(existing?.name ?? "");
  const [type, setType] = useState<LibraryType>(existing !== undefined ? asLibraryType(existing.type) : "movie");
  const [path, setPath] = useState(existing?.path ?? "");
  const [language, setLanguage] = useState(existing?.language ?? "");
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  // The detected-folders panel is one-way: it follows the typed path and stays
  // open until closed (a second-click toggle was the bad UX).
  const [detectOpen, setDetectOpen] = useState(false);
  const { data: detectedFolders = [], isFetching: detecting } = useDetectedFolders(detectOpen ? path : undefined);
  const createLibrary = useCreateLibrary();
  const updateLibrary = useUpdateLibrary();

  // The row arrives asynchronously — seed the form once it lands; the key on
  // the search param handles navigation, not arrival.
  useEffect(() => {
    if (!existing) return;
    setName(existing.name);
    setType(asLibraryType(existing.type));
    setPath(existing.path);
    setLanguage(existing.language ?? "");
  }, [existing]);

  // Path-lock mirror: the server rejects path changes once the library has
  // content — disable the field up front instead of relying on the 409.
  const pathLocked = existing !== undefined && existing.path !== "" && existing.item_count > 0;

  function close() {
    void navigate({ to: "/admin/libraries" });
  }

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (saving) return;
    setSaving(true);
    setError(null);
    try {
      if (existing) {
        const languageChanged = language !== (existing.language ?? "");
        await updateLibrary.mutateAsync({
          id: existing.id,
          body: {
            name: name.trim(),
            type,
            path: path.trim(),
            ...(languageChanged ? { language: language === "" ? null : language } : {}),
          },
        });
      } else {
        await createLibrary.mutateAsync({
          name: name.trim(),
          type,
          path: path.trim(),
          ...(language === "" ? {} : { language }),
        });
      }
      close();
    } catch (caught) {
      setError(isApiError(caught) ? apiErrorMessage(caught) : strings.common.unknownError);
      setSaving(false);
    }
  }

  const detectedHeading = path.trim()
    ? strings.admin.libraries.detectedFoldersIn(path.trim())
    : strings.admin.libraries.detectedFolders;

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) close();
      }}
      className="max-w-xl"
      title={existing ? strings.admin.libraries.edit : strings.admin.libraries.add}
      description={strings.admin.overview.librariesBody}
    >
      {editMode && existing === undefined ? (
        <PageSkeleton shape="form" showTitle className="mt-6" />
      ) : (
        <form className="space-y-5" onSubmit={(event) => void handleSubmit(event)}>
          <div className="space-y-2">
            <label htmlFor="lib-name" className="block text-label-md uppercase tracking-wider text-on-surface-variant">
              {strings.admin.libraries.name}
            </label>
            <input
              id="lib-name"
              value={name}
              onChange={(event) => setName(event.target.value)}
              placeholder={strings.admin.libraries.namePlaceholder}
              required
              className={adminInputClasses}
            />
          </div>

          <div className="space-y-2">
            <span className="block text-label-md uppercase tracking-wider text-on-surface-variant">
              {strings.admin.libraries.type}
            </span>
            <div role="group" aria-label={strings.admin.libraries.type} className="flex flex-wrap gap-1.5">
              {LIBRARY_TYPES.map((option) => (
                <button
                  key={option}
                  type="button"
                  onClick={() => setType(option)}
                  aria-pressed={type === option}
                  className={cn(
                    "rounded-full border px-3 py-1 text-xs transition-colors",
                    type === option
                      ? "border-accent-sea-glass bg-accent-sea-glass/15 text-accent-sea-glass"
                      : "border-outline-variant text-on-surface-variant hover:border-on-surface-variant",
                  )}
                >
                  {LIBRARY_TYPE_LABELS[option]}
                </button>
              ))}
            </div>
          </div>

          <div className="space-y-2">
            <label htmlFor="lib-language" className="block text-label-md uppercase tracking-wider text-on-surface-variant">
              {strings.admin.libraries.language}
            </label>
            <select
              id="lib-language"
              aria-describedby="lib-language-hint"
              value={language}
              onChange={(event) => setLanguage(event.target.value)}
              className={adminInputClasses}
            >
              <option value="">{strings.admin.libraries.languageDefault}</option>
              {SUPPORTED_LOCALES.map((locale) => (
                <option key={locale.code} value={locale.code}>
                  {locale.nativeName}
                </option>
              ))}
            </select>
            <p id="lib-language-hint" className="text-label-md text-on-surface-variant">
              {strings.admin.libraries.languageHint}
            </p>
          </div>

          <div className="space-y-2">
            <label htmlFor="lib-path" className="block text-label-md uppercase tracking-wider text-on-surface-variant">
              {strings.admin.libraries.path}
            </label>
            <div className="relative">
              <FolderOpen
                className="pointer-events-none absolute start-3 top-1/2 h-4 w-4 -translate-y-1/2 text-on-surface-variant"
                aria-hidden="true"
              />
              <input
                id="lib-path"
                dir="ltr"
                value={path}
                onChange={(event) => setPath(event.target.value)}
                placeholder={strings.admin.libraries.pathPlaceholder}
                required
                disabled={pathLocked}
                className={cn(adminInputClasses, "ps-10", pathLocked && "cursor-not-allowed opacity-60")}
              />
            </div>
            {pathLocked && <p className="text-label-md text-on-surface-variant">{strings.admin.libraries.pathLockedNote}</p>}
            <p className="text-label-md text-on-surface-variant">{strings.admin.libraries.pathNote}</p>

            <div className="flex items-center gap-2">
              <Button type="button" variant="ghost" className="gap-2 border border-outline-variant/30 bg-surface-container-high" onClick={() => setDetectOpen(true)}>
                <HardDrive className="h-4 w-4" aria-hidden="true" />
                {strings.admin.libraries.detectFolders}
              </Button>
              {detectOpen && (
                <Button type="button" variant="ghost" size="sm" className="gap-1.5" onClick={() => setDetectOpen(false)}>
                  {strings.common.close}
                </Button>
              )}
            </div>
            {detectOpen && (
              <div className="space-y-1.5">
                <p className="flex items-center justify-between text-label-md uppercase tracking-wider text-on-surface-variant">
                  {detectedHeading}
                  <button
                    type="button"
                    onClick={() => setDetectOpen(true)}
                    aria-label={strings.admin.libraries.refreshFolders}
                    className="flex items-center gap-1 rounded p-1 text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface"
                  >
                    <RefreshCw className={cn("h-3.5 w-3.5", detecting && "animate-spin")} aria-hidden="true" />
                  </button>
                </p>
                {detectedFolders.length === 0 ? (
                  <p className="text-sm text-on-surface-variant">{strings.admin.libraries.emptyBody}</p>
                ) : (
                  <ul className="max-h-48 space-y-1.5 overflow-y-auto">
                    {detectedFolders.map((detected) => (
                      <li key={detected.path}>
                        <button
                          type="button"
                          onClick={() => setPath(detected.path)}
                          className="flex w-full items-center gap-2 rounded-lg border border-outline-variant/30 bg-surface-container px-3 py-2 text-start text-sm text-on-surface transition-colors hover:border-outline-variant"
                        >
                          <HardDrive className="h-4 w-4 shrink-0 text-on-surface-variant" aria-hidden="true" />
                          <span dir="ltr" className="min-w-0 flex-1 truncate">{detected.path}</span>
                          <span className="text-xs text-on-surface-variant">{formatBytes(detected.size_bytes)}</span>
                        </button>
                      </li>
                    ))}
                  </ul>
                )}
              </div>
            )}
          </div>

          {error !== null && (
            <p role="alert" className="rounded-lg border border-error/40 bg-error-container/30 px-4 py-3 text-sm text-on-error-container">
              {error}
            </p>
          )}

          <div className="flex justify-end gap-3 border-t border-outline-variant/30 pt-4">
            <Button type="button" variant="outline" onClick={close}>
              {strings.admin.libraries.cancel}
            </Button>
            <Button type="submit" variant="accent" disabled={saving}>
              {saving ? strings.admin.libraries.saving : strings.admin.libraries.save}
            </Button>
          </div>
        </form>
      )}
    </Dialog>
  );
}
