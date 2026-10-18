import type { ReactNode } from "react";
import { ViewToggle } from "@/components/browse/ViewToggle";
import { VIEW_OPTIONS } from "@/components/browse/browse-options";
import type { ViewMode } from "@/lib/constants";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";
import {
  isSortField,
  SORT_FIELD_OPTIONS,
  sortFieldHint,
  sortFieldLabel,
  type FilterParams,
} from "@/lib/browse-model";
import { FilterChips } from "./FilterChips";
import { FilterSheet } from "./FilterSheet";
import { SortMenu } from "./SortMenu";

interface BrowseToolbarProps {
  /** The page-rendered heading block (title + count) — each surface keeps its
   *  own header design; the toolbar owns only the controls. Omit when the page
   *  already renders its own header above (the person page's avatar block). */
  heading?: ReactNode;
  /** Serialized sort list (URL form). */
  sort: string;
  /** The clause params from the URL; omitted by a surface with no clause
   *  vocabulary (the people index), which renders the row without filters. */
  filters?: FilterParams;
  /** Grid/list state; omitted by a surface with a single layout. */
  view?: ViewMode;
  onSortChange: (sort: string) => void;
  onFiltersChange?: (filters: FilterParams) => void;
  onViewChange?: (view: ViewMode) => void;
  /** Page-specific controls rendered below the toolbar row. */
  actions?: ReactNode;
}

/**
 * The shared browse toolbar: heading, compound filters, multi-key sort, and
 * the grid/list switcher. Every in-scope listing surface renders this so the
 * controls cannot drift between pages.
 */
export function BrowseToolbar({
  heading,
  sort,
  filters,
  view,
  onSortChange,
  onFiltersChange,
  onViewChange,
  actions,
}: BrowseToolbarProps) {
  return (
    <div className="mb-6 space-y-3">
      <div
        className={cn(
          "flex flex-col justify-between gap-4 sm:flex-row sm:items-end",
          !heading && "sm:justify-end",
        )}
      >
        {heading && <div>{heading}</div>}
        <div className="flex flex-wrap items-center gap-3 self-start sm:self-end">
          {filters !== undefined && onFiltersChange !== undefined && (
            <FilterSheet filters={filters} onChange={onFiltersChange} />
          )}
          <SortMenu
            value={sort}
            onChange={onSortChange}
            fields={SORT_FIELD_OPTIONS}
            isField={isSortField}
            fieldLabel={(field) => (isSortField(field) ? sortFieldLabel(field) : field)}
            fieldHint={sortFieldHint}
            defaultField="title"
            tiebreakerField="year"
            label={strings.library.sortBy}
          />
          {view !== undefined && onViewChange !== undefined && (
            <ViewToggle
              label={strings.library.viewMode}
              value={view}
              options={VIEW_OPTIONS}
              onChange={onViewChange}
            />
          )}
        </div>
      </div>
      {filters !== undefined && onFiltersChange !== undefined && (
        <FilterChips filters={filters} onChange={onFiltersChange} />
      )}
      {actions}
    </div>
  );
}
