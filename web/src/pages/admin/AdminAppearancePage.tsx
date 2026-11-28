import { useEffect, useRef, useState, type ChangeEvent } from "react";
import { Palette, Trash2 } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { useTheme, useSetThemePreview } from "@/features/theming/hooks/use-theme";
import {
  useActivateTheme,
  useDeleteTheme,
  useImportTheme,
  useThemes,
} from "@/features/theming/hooks/use-themes";
import { resolveTheme } from "@/features/theming/lib/resolve";
import {
  parseThemePackage,
  ThemeError,
  type ResolvedTheme,
  type ThemePackage,
} from "@/features/theming/lib/schema";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type ThemeSummary = components["schemas"]["ThemeSummaryResponse"];

/** Read a selected file. `FileReader` is used instead of `Blob.text()` so the
 *  upload path also works on older Safari and in jsdom. */
function readFile(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(typeof reader.result === "string" ? reader.result : "");
    reader.onerror = () => reject(reader.error ?? new Error("file read failed"));
    reader.readAsText(file);
  });
}

/** Admin appearance: choose the server theme or import a package. Selecting a
 *  file previews it live; activating reloads so the render-blocking boot
 *  script applies it before the first paint. */
export function AdminAppearancePage() {
  const { data: themes = [], isPending, isError, refetch } = useThemes();
  const activeTheme = useTheme();
  const setPreviewTheme = useSetThemePreview();
  const importTheme = useImportTheme();
  const activateTheme = useActivateTheme();
  const deleteTheme = useDeleteTheme();
  const fileRef = useRef<HTMLInputElement>(null);

  const [pending, setPending] = useState<ThemePackage | null>(null);
  const [preview, setPreview] = useState<ResolvedTheme | null>(null);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [importError, setImportError] = useState<string | null>(null);
  const [imported, setImported] = useState<string | null>(null);
  const [deleteTarget, setDeleteTarget] = useState<ThemeSummary | null>(null);
  const [mutationError, setMutationError] = useState<string | null>(null);

  // Leaving the page must never strand the admin in a preview.
  useEffect(() => {
    return () => setPreviewTheme(null);
  }, [setPreviewTheme]);

  function stopPreview() {
    setPreviewTheme(null);
    setPreview(null);
    setPending(null);
    setPreviewError(null);
    if (fileRef.current) fileRef.current.value = "";
  }

  function pickFile(event: ChangeEvent<HTMLInputElement>) {
    const file = event.target.files?.[0];
    if (!file) return;
    setPreviewError(null);
    setImportError(null);
    setImported(null);
    if (file.size > 1_000_000) {
      setPending(null);
      setPreview(null);
      setPreviewError(strings.admin.appearance.fileTooLarge);
      return;
    }

    void readFile(file)
      .then((text) => {
        const pkg = parseThemePackage(text);
        setPending(pkg);

        // A standalone package can be previewed immediately. An extended
        // package needs the server's full built-in/upload catalog, so it is
        // previewed after import (and activation).
        if (pkg.extends) {
          setPreview(null);
          setPreviewError(strings.admin.appearance.previewExtended);
          return;
        }
        const resolved = resolveTheme(pkg);
        setPreviewTheme(resolved);
        setPreview(resolved);
      })
      .catch((error: unknown) => {
        setPending(null);
        setPreview(null);
        setPreviewError(
          error instanceof ThemeError
            ? error.message
            : strings.admin.appearance.previewError,
        );
      });
  }

  function submitImport() {
    if (!pending) return;
    setImportError(null);
    importTheme.mutate(
      { manifest: pending },
      {
        onSuccess: () => {
          setImported(strings.admin.appearance.imported);
          stopPreview();
        },
        onError: (error) => {
          setImportError(
            isApiError(error) ? error.message : strings.common.unknownError,
          );
        },
      },
    );
  }

  function activate(id: string) {
    setMutationError(null);
    activateTheme.mutate(id, {
      onSuccess: () => window.location.reload(),
      onError: (error) => {
        setMutationError(
          isApiError(error) ? error.message : strings.common.unknownError,
        );
      },
    });
  }

  function confirmDelete() {
    if (!deleteTarget) return;
    setMutationError(null);
    deleteTheme.mutate(deleteTarget.id, {
      onSuccess: () => setDeleteTarget(null),
      onError: (error) => {
        setMutationError(
          isApiError(error) ? error.message : strings.common.unknownError,
        );
      },
    });
  }

  return (
    <AdminPageLayout title={strings.admin.appearance.title} body={strings.admin.appearance.body}>
      {isPending ? (
        <PageSkeleton shape="table" />
      ) : isError ? (
        <ErrorState
          className="min-h-0"
          title={strings.admin.appearance.loadError}
          action={
            <Button variant="outline" onClick={() => void refetch()}>
              {strings.error.retry}
            </Button>
          }
        />
      ) : (
        <div className="space-y-8">
          <section className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
            <div className="flex flex-wrap items-center gap-2 text-sm text-on-surface">
              <Palette className="h-4 w-4 text-accent-sea-glass" aria-hidden="true" />
              <span className="text-on-surface-variant">
                {strings.admin.appearance.current}:
              </span>
              <span className="font-medium">
                {activeTheme?.name ?? strings.admin.appearance.defaultName}
              </span>
            </div>

            <div className="mt-5 space-y-3">
              <label className="block text-label-md uppercase tracking-wider text-on-surface-variant">
                {strings.admin.appearance.import}
              </label>
              <input
                ref={fileRef}
                type="file"
                accept=".json,application/json"
                aria-label={strings.admin.appearance.import}
                onChange={pickFile}
                className="block w-full cursor-pointer rounded-lg border border-outline-variant/40 bg-surface-container-high px-3 py-2 text-sm text-on-surface file:mr-3 file:rounded-md file:border-0 file:bg-surface-container-highest file:px-3 file:py-1.5 file:text-on-surface"
              />
              <p className="text-xs text-on-surface-variant">{strings.admin.appearance.importHint}</p>

              {preview && (
                <p role="status" className="text-sm text-accent-sea-glass">
                  {strings.admin.appearance.previewing}: {preview.name}
                </p>
              )}
              {previewError && (
                <p role="alert" className="text-sm text-error">
                  {previewError}
                </p>
              )}
              {importError && (
                <p role="alert" className="text-sm text-error">
                  {importError}
                </p>
              )}
              {imported && (
                <p role="status" className="text-sm text-accent-sea-glass">
                  {imported}
                </p>
              )}
              {mutationError && (
                <p role="alert" className="text-sm text-error">
                  {mutationError}
                </p>
              )}

              <div className="flex flex-wrap gap-2">
                <Button
                  variant="accent"
                  onClick={submitImport}
                  disabled={!pending || importTheme.isPending}
                >
                  {importTheme.isPending
                    ? strings.admin.appearance.importing
                    : strings.admin.appearance.import}
                </Button>
                {preview && (
                  <Button variant="outline" onClick={stopPreview}>
                    {strings.admin.appearance.resetPreview}
                  </Button>
                )}
              </div>
            </div>
          </section>

          <section className="space-y-2">
            {themes.length === 0 ? (
              <EmptyState
                title={strings.admin.appearance.empty}
                body={strings.admin.appearance.emptyBody}
              />
            ) : (
              <ul className="divide-y divide-outline-variant/20 rounded-xl border border-outline-variant/30">
                {themes.map((theme) => (
                  <li
                    key={theme.id}
                    className="flex flex-wrap items-center justify-between gap-3 px-4 py-3"
                  >
                    <div className="min-w-0">
                      <div className="flex flex-wrap items-center gap-2">
                        <p className="truncate text-sm font-medium text-on-surface">{theme.name}</p>
                        <Badge variant="outline">
                          {theme.source === "builtin"
                            ? strings.admin.appearance.builtin
                            : strings.admin.appearance.upload}
                        </Badge>
                        {theme.active && (
                          <Badge variant="accent">{strings.admin.appearance.active}</Badge>
                        )}
                      </div>
                      {theme.description && (
                        <p className="mt-0.5 text-xs text-on-surface-variant">{theme.description}</p>
                      )}
                    </div>
                    <div className="flex items-center gap-2">
                      {!theme.active && (
                        <Button
                          size="sm"
                          variant="outline"
                          onClick={() => activate(theme.id)}
                          disabled={activateTheme.isPending}
                        >
                          {activateTheme.isPending
                            ? strings.admin.appearance.activating
                            : strings.admin.appearance.activate}
                        </Button>
                      )}
                      {theme.source === "upload" && !theme.active && (
                        <Button
                          size="sm"
                          variant="ghost"
                          aria-label={`${strings.admin.appearance.delete} ${theme.name}`}
                          onClick={() => {
                            setMutationError(null);
                            setDeleteTarget(theme);
                          }}
                        >
                          <Trash2 className="h-4 w-4" aria-hidden="true" />
                        </Button>
                      )}
                    </div>
                  </li>
                ))}
              </ul>
            )}
          </section>
        </div>
      )}

      <ConfirmDialog
        open={deleteTarget !== null}
        onOpenChange={(open) => {
          if (!open) setDeleteTarget(null);
        }}
        title={strings.admin.appearance.deleteTitle}
        description={
          deleteTarget
            ? strings.admin.appearance.deleteBody(deleteTarget.name)
            : undefined
        }
        confirmLabel={strings.admin.appearance.deleteConfirm}
        busyLabel={strings.admin.appearance.deleting}
        busy={deleteTheme.isPending}
        error={mutationError !== null}
        errorMessage={mutationError ?? undefined}
        onConfirm={confirmDelete}
      />
    </AdminPageLayout>
  );
}
