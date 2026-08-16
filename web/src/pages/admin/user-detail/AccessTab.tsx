import { useEffect, useState } from "react";
import { Check } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { ErrorState } from "@/components/ui/ErrorState";
import { Skeleton } from "@/components/ui/Skeleton";
import { Switch } from "@/components/ui/Switch";
import { useLibraries } from "@/hooks/use-libraries";
import { useSetUserLibraries, useUserLibraries } from "@/hooks/use-admin-users";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type UserResponse = components["schemas"]["UserResponse"];

export interface AccessTabProps {
  userId: string;
  /** The user being edited — the admin flag decides whether grants apply. */
  user: UserResponse;
}

/** Library-access tab — which libraries the user can see. Libraries come from
 *  `useLibraries` (real), the current grants from `GET /users/{id}/libraries`,
 *  and the save replaces them via `PUT /users/{id}/libraries`.
 *
 *  Admin accounts always see every library — the toggle list is replaced by a
 *  note (grants only restrict standard accounts). */
export function AccessTab({ userId, user }: AccessTabProps) {
  const { data: libraries = [], isPending: librariesPending, isError: librariesError, refetch } = useLibraries();
  const { data: grants } = useUserLibraries(userId);
  const setLibraries = useSetUserLibraries();
  const [libraryIds, setLibraryIds] = useState<string[]>([]);
  const [dirty, setDirty] = useState(false);
  const [saved, setSaved] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);

  // Seed the draft from the server grants when they arrive — but only while
  // the draft is untouched. Once the admin edits, an in-flight save's refetch
  // must never clobber the switches mid-edit (ADR-042: no prop-sync effects
  // for editable state).
  useEffect(() => {
    if (grants && !dirty) setLibraryIds(grants);
  }, [grants, dirty]);

  function toggle(libraryId: string, granted: boolean) {
    setLibraryIds((current) => (granted ? [...current, libraryId] : current.filter((entry) => entry !== libraryId)));
    setDirty(true);
    setSaved(false);
  }

  async function save() {
    setSaveError(null);
    try {
      await setLibraries.mutateAsync({ id: userId, libraryIds });
      setDirty(false);
      setSaved(true);
    } catch (err) {
      setSaveError(isApiError(err) ? err.message : strings.admin.users.errorSaving);
    }
  }

  if (librariesError) {
    return (
      <ErrorState
        title={strings.error.generic}
        action={
          <Button variant="outline" onClick={() => void refetch()}>
            {strings.error.retry}
          </Button>
        }
      />
    );
  }

  // Admins bypass grants — show the explanation instead of a non-functional
  // toggle list (the confusion the original UI caused when editing an admin).
  if (user.is_admin) {
    return (
      <section aria-label={strings.admin.users.libraryAccess}>
        <h2 className="text-headline-md font-headline-md text-on-surface">{strings.admin.users.accessTitle}</h2>
        <p className="mt-3 rounded-xl border border-outline-variant/30 bg-surface-container px-4 py-3 text-sm text-on-surface-variant">
          {strings.admin.users.adminSeesAllLibraries}
        </p>
      </section>
    );
  }

  return (
    <section aria-label={strings.admin.users.libraryAccess}>
      <h2 className="text-headline-md font-headline-md text-on-surface">{strings.admin.users.accessTitle}</h2>
      <ul className="mt-4 space-y-3">
        {librariesPending
          ? Array.from({ length: 3 }, (_, index) => <Skeleton key={index} className="h-16 w-full rounded-lg" />)
          : libraries.map((library) => (
              <li
                key={library.id}
                className="flex items-center justify-between rounded-lg border border-outline-variant/30 bg-surface-container px-4 py-3"
              >
                <span>
                  <span className="block text-sm font-medium text-on-surface">{library.name}</span>
                  <span className="block text-xs text-on-surface-variant">{strings.admin.itemsCount(library.item_count)}</span>
                </span>
                <Switch
                  checked={libraryIds.includes(library.id)}
                  onCheckedChange={(value) => toggle(library.id, value)}
                  disabled={setLibraries.isPending}
                  label={library.name}
                />
              </li>
            ))}
      </ul>
      <div className="mt-5 flex items-center gap-3">
        {saved && (
          <span role="status" aria-live="polite" className="flex items-center gap-1.5 text-sm text-accent-sea-glass">
            <Check className="h-4 w-4" aria-hidden="true" />
            {strings.admin.users.saved}
          </span>
        )}
        {saveError && (
          <span role="alert" className="text-sm text-error">
            {saveError}
          </span>
        )}
        <Button variant="accent" onClick={() => void save()} disabled={setLibraries.isPending} className="ml-auto">
          {setLibraries.isPending ? strings.admin.users.saving : strings.admin.users.save}
        </Button>
      </div>
    </section>
  );
}
