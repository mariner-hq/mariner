import { X } from "lucide-react";
import { useGenres } from "@/hooks/use-genres";
import { useLibraries } from "@/hooks/use-libraries";
import { usePersonNames } from "@/hooks/use-people";
import { strings } from "@/lib/strings";
import {
  clauseLabel,
  filterClauses,
  paramKey,
  withoutParam,
  type FilterParams,
} from "@/lib/browse-model";

/**
 * The active-filter chip row — one removable chip per clause plus a "clear
 * all". Removing a chip is the per-filter undo; the URL is the state, so the
 * browser back button undoes too. Chip text is derived from the clause, so a
 * renamed genre never shows a stale label.
 */
export function FilterChips({
  filters,
  onChange,
}: {
  /** The clause params from the URL. */
  filters: FilterParams;
  onChange: (next: FilterParams) => void;
}) {
  const clauses = filterClauses(filters);
  const personIds = clauses.flatMap((clause) =>
    clause.field === "person" && clause.value.type === "text_list" ? clause.value.value : [],
  );
  const { data: genres = [] } = useGenres();
  const { data: libraries = [] } = useLibraries();
  const personNames = usePersonNames(personIds);
  if (clauses.length === 0) return null;

  const lookups = {
    genreName: (id: string) => genres.find((genre) => genre.id === id)?.name,
    libraryName: (id: string) => libraries.find((library) => library.id === id)?.name,
    personName: (id: string) => personNames.get(id),
  };

  return (
    <div className="flex flex-wrap items-center gap-2">
      {clauses.map((clause) => {
        const label = clauseLabel(clause, lookups);
        return (
          <span
            key={paramKey(clause.field, clause.operator)}
            className="inline-flex items-center gap-1 rounded-full border border-outline-variant bg-surface-container px-3 py-1 text-label-md text-on-surface"
          >
            {label}
            <button
              type="button"
              aria-label={`${strings.browse.removeFilter}: ${label}`}
              onClick={() => onChange(withoutParam(filters, paramKey(clause.field, clause.operator)))}
              className="rounded-full p-0.5 text-on-surface-variant transition-colors hover:text-error"
            >
              <X className="h-3.5 w-3.5" aria-hidden="true" />
            </button>
          </span>
        );
      })}
      <button
        type="button"
        onClick={() => onChange({})}
        className="text-label-md text-on-surface-variant underline-offset-2 transition-colors hover:text-on-surface hover:underline"
      >
        {strings.browse.clearAll}
      </button>
    </div>
  );
}
