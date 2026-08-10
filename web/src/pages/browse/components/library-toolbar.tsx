import { ChevronDown, Film, Grid2x2, List, SortAsc } from "lucide-react";
import { DropdownMenu, DropdownMenuItem } from "@/components/ui/dropdown-menu";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import { SORT_MODES, type SortMode } from "@/lib/constants";

const SORT_LABELS: Record<SortMode, string> = {
  recent: strings.library.recentlyAdded,
  title: strings.library.title,
  year: strings.library.year,
};

interface LibraryToolbarProps {
  name: string;
  countLabel: string;
  sort: SortMode;
  view: "grid" | "list";
  onSort: (next: SortMode) => void;
  onView: (next: "grid" | "list") => void;
}

/** Library header with name, item count, sort dropdown, and grid/list toggle. */
export function LibraryToolbar({ name, countLabel, sort, view, onSort, onView }: LibraryToolbarProps) {
  return (
    <div className="mb-8 flex flex-col justify-between gap-4 border-b border-outline-variant/30 pb-4 sm:flex-row sm:items-end">
      <div>
        <h1 className="text-display-hero font-display-hero uppercase tracking-wider text-on-surface">{name}</h1>
        <p className="mt-2 flex items-center gap-2 text-numeral-data text-on-surface-variant">
          <Film className="h-4 w-4" aria-hidden="true" />
          {countLabel}
        </p>
      </div>
      <div className="flex items-center gap-3 self-start sm:self-end">
        <DropdownMenu
          label={strings.library.sortBy}
          align="left"
          trigger={
            <span className="inline-flex items-center gap-2 rounded-lg border border-outline-variant bg-surface-container-high px-3 py-1.5 text-label-md text-on-surface transition-colors hover:bg-surface-container">
              <SortAsc className="h-4 w-4" aria-hidden="true" />
              {SORT_LABELS[sort]}
              <ChevronDown className="h-4 w-4" aria-hidden="true" />
            </span>
          }
        >
          {SORT_MODES.map((mode) => (
            <DropdownMenuItem key={mode} onSelect={() => onSort(mode)}>
              {SORT_LABELS[mode]}
            </DropdownMenuItem>
          ))}
        </DropdownMenu>
        <div className="flex rounded-lg border border-outline-variant bg-surface-container-high p-1">
          <button
            type="button"
            aria-label={strings.library.gridView}
            onClick={() => onView("grid")}
            className={cn(
              "rounded-md p-1.5 transition-colors",
              view === "grid" ? "bg-secondary-container text-accent-sea-glass" : "text-on-surface-variant hover:text-on-surface",
            )}
          >
            <Grid2x2 className="h-4 w-4" />
          </button>
          <button
            type="button"
            aria-label={strings.library.listView}
            onClick={() => onView("list")}
            className={cn(
              "rounded-md p-1.5 transition-colors",
              view === "list" ? "bg-secondary-container text-accent-sea-glass" : "text-on-surface-variant hover:text-on-surface",
            )}
          >
            <List className="h-4 w-4" />
          </button>
        </div>
      </div>
    </div>
  );
}
