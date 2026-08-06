import type { Dispatch, SetStateAction } from "react";
import { Switch } from "@/components/ui/switch";
import type { components } from "@/types/api";
import { strings } from "@/lib/strings";

export interface AccessTabProps {
  libraryIds: string[];
  setLibraryIds: Dispatch<SetStateAction<string[]>>;
  libraries: components["schemas"]["LibraryResponse"][];
}

/** Library-access tab — which libraries the user can see. */
export function AccessTab({ libraryIds, setLibraryIds, libraries }: AccessTabProps) {
  return (
    <section aria-label={strings.admin.users.libraryAccess}>
      <h2 className="text-headline-md font-headline-md text-on-surface">{strings.admin.users.accessTitle}</h2>
      <ul className="mt-4 space-y-3">
        {libraries.map((library) => {
          const granted = libraryIds.includes(library.id);
          return (
            <li
              key={library.id}
              className="flex items-center justify-between rounded-lg border border-outline-variant/30 bg-surface-container px-4 py-3"
            >
              <span>
                <span className="block text-sm font-medium text-on-surface">{library.name}</span>
                <span className="block text-xs text-on-surface-variant">{strings.admin.itemsCount(library.item_count)}</span>
              </span>
              <Switch
                checked={granted}
                onCheckedChange={(value) =>
                  setLibraryIds((current) => (value ? [...current, library.id] : current.filter((entry) => entry !== library.id)))
                }
                label={library.name}
              />
            </li>
          );
        })}
      </ul>
    </section>
  );
}
