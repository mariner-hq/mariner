import { Film } from "lucide-react";
import { SORT_OPTIONS, VIEW_OPTIONS } from "@/components/browse/browse-options";
import { SortMenu } from "@/components/browse/SortMenu";
import { ViewToggle } from "@/components/browse/ViewToggle";
import type { SortMode, ViewMode } from "@/lib/constants";
import { strings } from "@/lib/strings";

interface LibraryToolbarProps {
  name: string;
  countLabel: string;
  sort: SortMode;
  view: ViewMode;
  onSort: (next: SortMode) => void;
  onView: (next: ViewMode) => void;
}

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
        <SortMenu label={strings.library.sortBy} value={sort} options={SORT_OPTIONS} onChange={onSort} />
        <ViewToggle
          label={strings.library.viewMode}
          value={view}
          options={VIEW_OPTIONS}
          onChange={onView}
        />
      </div>
    </div>
  );
}
