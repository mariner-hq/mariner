import { useState } from "react";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { FolderOpen, HardDrive, X } from "lucide-react";
import { AdminNav } from "@/components/admin/admin-nav";
import { FIELD_INPUT_CLASSES as adminInputClasses } from "@/lib/constants";
import { Button } from "@/components/ui/button";
import { Select } from "@/components/ui/select";
import { useLibrary } from "@/hooks/use-libraries";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type LibraryResponse = components["schemas"]["LibraryResponse"];

const SUGGESTED_PATHS = ["/media/movies", "/media/tv", "/media/music", "/srv/nas/media"];

/** Add / edit library form (11 add-edit library). */
export function AdminLibraryFormPage() {
  const { library } = useSearch({ from: "/auth-guard/shell/admin/libraries/new" });
  const { data: existing } = useLibrary(library ?? "");
  // Keyed by the search param: the route is reused for add and per-library
  // edit, so the form's local state must reset when the target changes.
  return <LibraryForm key={library ?? "new"} existing={existing} />;
}

function LibraryForm({ existing }: { existing: LibraryResponse | undefined }) {
  const navigate = useNavigate();
  // Form state seeds from `existing` at mount — fine today (useLibrary's mock
  // initialData resolves synchronously; the key below handles navigation). At
  // the API swap, gate the form on the loaded row or re-key on its arrival,
  // otherwise an async query would mount empty and never catch up (ADR-038).
  const [name, setName] = useState(existing?.name ?? "");
  const [type, setType] = useState(existing?.type ?? "movie");
  const [path, setPath] = useState("");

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
      <AdminNav />

      <form
        className="mt-6 space-y-5 rounded-xl border border-outline-variant/30 bg-surface-container p-5"
        onSubmit={(event) => {
          event.preventDefault();
          void navigate({ to: "/admin/libraries" });
        }}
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
          <label htmlFor="lib-type" className="block text-label-md uppercase tracking-wider text-on-surface-variant">
            {strings.admin.libraries.type}
          </label>
          <Select
            id="lib-type"
            value={type}
            onChange={(event) => setType(event.target.value)}
            options={["movie", "tv", "music"]}
            className="w-full"
          />
        </div>
        <div className="space-y-2">
          <label htmlFor="lib-path" className="block text-label-md uppercase tracking-wider text-on-surface-variant">
            {strings.admin.libraries.path}
          </label>
          <div className="relative">
            <FolderOpen className="pointer-events-none absolute left-3 top-1/2 h-4 w-4 -translate-y-1/2 text-on-surface-variant" aria-hidden="true" />
            <input
              id="lib-path"
              value={path}
              onChange={(event) => setPath(event.target.value)}
              placeholder={strings.admin.libraries.pathPlaceholder}
              required
              className={cn(adminInputClasses, "pl-10")}
            />
          </div>
          <p className="text-label-md text-on-surface-variant">{strings.admin.libraries.suggested}</p>
          <div className="flex flex-wrap gap-2">
            {SUGGESTED_PATHS.map((suggested) => (
              <button
                key={suggested}
                type="button"
                onClick={() => setPath(suggested)}
                className="flex items-center gap-1.5 rounded-full border border-outline-variant px-3 py-1 text-xs text-on-surface-variant transition-colors hover:border-accent-sea-glass hover:text-accent-sea-glass"
              >
                <HardDrive className="h-3.5 w-3.5" aria-hidden="true" />
                {suggested}
              </button>
            ))}
          </div>
        </div>
        <div className="flex justify-end gap-3 pt-2">
          <Button type="button" variant="ghost" onClick={() => void navigate({ to: "/admin/libraries" })}>
            {strings.admin.libraries.cancel}
          </Button>
          <Button type="submit" variant="accent">
            {strings.admin.libraries.save}
          </Button>
        </div>
      </form>
    </div>
  );
}
