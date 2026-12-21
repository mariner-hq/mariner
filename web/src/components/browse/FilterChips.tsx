import { useGenres } from "@/hooks/use-genres";
import { useLibraries } from "@/hooks/use-libraries";
import { usePersonNames } from "@/hooks/use-people";
import { FilterChip } from "@/components/browse/FilterPopover";
import { genreLabel } from "@/lib/format";
import { strings } from "@/lib/strings";
import {
  clauseLabel,
  filterClauses,
  paramKey,
  withoutParam,
  type FilterParams,
} from "@/lib/browse-model";

/** The active-filter chip row; the URL is the state, so browser back undoes a removal too.
 *  Chip text is derived from the clause, so a renamed genre never shows a stale label. */
export function FilterChips({
  filters,
  onChange,
}: {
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
    genreName: (id: string) => {
      const match = genres.find((genre) => genre.id === id);
      return match && genreLabel(match.key, match.name);
    },
    libraryName: (id: string) => libraries.find((library) => library.id === id)?.name,
    personName: (id: string) => personNames.get(id),
  };

  return (
    <div className="flex flex-wrap items-center gap-2">
      {clauses.map((clause) => {
        const label = clauseLabel(clause, lookups);
        return (
          <FilterChip
            key={paramKey(clause.field, clause.operator)}
            label={label}
            removeLabel={`${strings.browse.removeFilter}: ${label}`}
            onRemove={() => onChange(withoutParam(filters, paramKey(clause.field, clause.operator)))}
          />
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
