import { useEffect, useState, type FormEvent } from "react";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { FolderOpen, HardDrive, X } from "lucide-react";
import { AdminNav } from "@/components/admin/AdminNav";
import { Button } from "@/components/ui/Button";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { useCreateLibrary, useDetectedFolders, useLibrary, useUpdateLibrary } from "@/hooks/use-libraries";
import { isApiError } from "@/lib/api";
import { FIELD_INPUT_CLASSES as adminInputClasses } from "@/lib/constants";
import { LIBRARY_TYPES, LIBRARY_TYPE_LABELS, asLibraryType, type LibraryType } from "@/lib/constants";
import { formatBytes } from "@/lib/format";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type LibraryResponse = components["schemas"]["LibraryResponse"];

/** Add / edit library form (11 add-edit library, P11.2, MAR-101). */
export function AdminLibraryFormPage() {
  const { library } = useSearch({ from: "/auth-guard/shell/admin/libraries/new" });
  const { data: existing } = useLibrary(library ?? "");
  // Keyed by the search param: the route is reused for add and per-library
  // edit, so the form's local state must reset when the target changes.
  return <LibraryForm key={library ?? "new"} existing={existing} editMode={library !== undefined} />;
}

function LibraryForm({ existing, editMode }: { existing: LibraryResponse | undefined; editMode: boolean }) {
  const navigate = useNavigate();
  const [name, setName] = useState(existing?.name ?? "");
  const [type, setType] = useState<LibraryType>(existing !== undefined ? asLibraryType(existing.type) : "movie");
  const [path, setPath] = useState(existing?.path ?? "");
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [detectOpen, setDetectOpen] = useState(false);
  const { data: detectedFolders = [] } = useDetectedFolders();
  const createLibrary = useCreateLibrary();
  const updateLibrary = useUpdateLibrary();

  // The row arrives asynchronously (real API) — seed the form once it lands
  // (ADR-038); the key on the search param handles navigation, not arrival.
  useEffect(() => {
    if (!existing) return;
    setName(existing.name);
    setType(asLibraryType(existing.type));
    setPath(existing.path);
  }, [existing]);

  // Path-lock mirror (plan §5.5): the server rejects path changes once the
  // library has content — disable the field up front instead of relying on
  // the 409 round-trip.
  const pathLocked = existing !== undefined && existing.path !== "" && existing.item_count > 0;

  if (editMode && existing === undefined) {
    return (
      <div className="mx-auto max-w-xl py-4">
        <button
          type="button"
          aria-label={strings.common.back}
          onClick={() => void navigate({ to: "/admin/libraries" })}
          className="mb-4 rounded-full p-2 text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface"
        >
          <X className="h-5 w-5" />
        </button>
        <PageSkeleton shape="form" showTitle className="mt-6" />
      </div>
    );
  }

  async function handleSubmit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    if (saving) return;
    setSaving(true);
    setError(null);
    try {
      if (existing) {
        await updateLibrary.mutateAsync({
          id: existing.id,
          body: { name: name.trim(), type, path: path.trim() },
        });
      } else {
        await createLibrary.mutateAsync({ name: name.trim(), type, path: path.trim() });
      }
      void navigate({ to: "/admin/libraries" });
    } catch (caught) {
      setError(isApiError(caught) ? caught.message : strings.common.unknownError);
      setSaving(false);
    }
  }

  return (
    <div className="mx-auto max-w-xl py-4">
      <button
        type="button"
        aria-label={strings.common.back}
        onClick={() => void navigate({ to: "/admin/libraries" })}
        className="mb-4 rounded-full p-2 text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface"
      >
        <X className="h-5 w-5" />
      </button>
      <h1 className="text-headline-lg font-headline-lg text-on-surface">
        {existing ? strings.admin.libraries.edit : strings.admin.libraries.add}
      </h1>
      <p className="mt-1 text-body-md text-on-surface-variant">{strings.admin.overview.librariesBody}</p>
      <AdminNav className="lg:hidden" />

      <form
        className="mt-6 space-y-5 rounded-xl border border-outline-variant/30 bg-surface-container p-5"
        onSubmit={(event) => void handleSubmit(event)}
      >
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
          <label htmlFor="lib-path" className="block text-label-md uppercase tracking-wider text-on-surface-variant">
            {strings.admin.libraries.path}
          </label>
          <div className="relative">
            <FolderOpen
              className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-on-surface-variant"
              aria-hidden="true"
            />
            <input
              id="lib-path"
              value={path}
              onChange={(event) => setPath(event.target.value)}
              placeholder={strings.admin.libraries.pathPlaceholder}
              required
              disabled={pathLocked}
              className={cn(adminInputClasses, "pl-10", pathLocked && "cursor-not-allowed opacity-60")}
            />
          </div>
          {pathLocked && <p className="text-label-md text-on-surface-variant">{strings.admin.libraries.pathLockedNote}</p>}
          <p className="text-label-md text-on-surface-variant">{strings.admin.libraries.pathNote}</p>

          <Button type="button" variant="outline" className="gap-2" onClick={() => setDetectOpen((open) => !open)}>
            <HardDrive className="h-4 w-4" aria-hidden="true" />
            {strings.admin.libraries.detectFolders}
          </Button>
          {detectOpen && (
            <div className="space-y-1.5">
              <p className="text-label-md uppercase tracking-wider text-on-surface-variant">
                {strings.admin.libraries.detectedFolders}
              </p>
              {detectedFolders.length === 0 ? (
                <p className="text-sm text-on-surface-variant">{strings.admin.libraries.emptyBody}</p>
              ) : (
                <ul className="space-y-1.5">
                  {detectedFolders.map((detected) => (
                    <li key={detected.path}>
                      <button
                        type="button"
                        onClick={() => setPath(detected.path)}
                        className="flex w-full items-center gap-2 rounded-lg border border-outline-variant/30 bg-surface-container-high px-3 py-2 text-left text-sm text-on-surface transition-colors hover:border-accent-sea-glass"
                      >
                        <HardDrive className="h-4 w-4 shrink-0 text-on-surface-variant" aria-hidden="true" />
                        <span className="min-w-0 flex-1 truncate">{detected.path}</span>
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

        <div className="flex justify-end gap-3 pt-2">
          <Button type="button" variant="ghost" onClick={() => void navigate({ to: "/admin/libraries" })}>
            {strings.admin.libraries.cancel}
          </Button>
          <Button type="submit" variant="accent" disabled={saving}>
            {saving ? strings.admin.libraries.saving : strings.admin.libraries.save}
          </Button>
        </div>
      </form>
    </div>
  );
}
