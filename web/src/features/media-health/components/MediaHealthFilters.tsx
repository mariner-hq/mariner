import {
  FilterChip,
  FilterGroup,
  FilterPopover,
  ToggleChip,
} from "@/components/browse/FilterPopover";
import { strings } from "@/lib/strings";
import { bucketLabel, type PendingFilter } from "../lib/media-health";

export interface MediaHealthLibraryOption {
  id: string;
  name: string;
}

export function MediaHealthFilters({
  filter,
  libraries,
  onChange,
}: {
  filter: PendingFilter;
  libraries: readonly MediaHealthLibraryOption[];
  onChange: (next: PendingFilter) => void;
}) {
  const activeCount =
    Number(filter.type !== "") + Number(filter.libraryId !== "") + Number(filter.bucket !== "");
  const selectedLibrary = libraries.find((library) => library.id === filter.libraryId);
  const typeLabel =
    filter.type === "movie"
      ? strings.admin.healthReal.filters.movies
      : strings.admin.healthReal.filters.tvShows;

  return (
    <div className="flex flex-col items-end gap-2">
      <FilterPopover
        activeCount={activeCount}
        contentClassName="w-72 max-h-[70vh] overflow-y-auto p-4"
      >
        <div className="space-y-4">
          <FilterGroup label={strings.admin.healthReal.filters.type}>
            <ToggleChip
              active={filter.type === ""}
              onClick={() => onChange({ ...filter, type: "" })}
            >
              {strings.admin.healthReal.filters.allTypes}
            </ToggleChip>
            <ToggleChip
              active={filter.type === "movie"}
              onClick={() => onChange({ ...filter, type: "movie" })}
            >
              {strings.admin.healthReal.filters.movies}
            </ToggleChip>
            <ToggleChip
              active={filter.type === "tv"}
              onClick={() => onChange({ ...filter, type: "tv" })}
            >
              {strings.admin.healthReal.filters.tvShows}
            </ToggleChip>
          </FilterGroup>

          <FilterGroup label={strings.admin.healthReal.filters.library}>
            <ToggleChip
              active={filter.libraryId === ""}
              onClick={() => onChange({ ...filter, libraryId: "" })}
            >
              {strings.admin.healthReal.filters.allLibraries}
            </ToggleChip>
            {libraries.map((library) => (
              <ToggleChip
                key={library.id}
                active={filter.libraryId === library.id}
                onClick={() => onChange({ ...filter, libraryId: library.id })}
                ariaLabel={`${strings.admin.healthReal.filters.library}: ${library.name}`}
              >
                {library.name}
              </ToggleChip>
            ))}
          </FilterGroup>

          <FilterGroup label={strings.admin.healthReal.filters.bucket}>
            <ToggleChip
              active={filter.bucket === ""}
              onClick={() => onChange({ ...filter, bucket: "" })}
            >
              {strings.admin.healthReal.filters.allBuckets}
            </ToggleChip>
            {(["missing", "needs_review", "fallback", "unmatched"] as const).map((bucket) => (
              <ToggleChip
                key={bucket}
                active={filter.bucket === bucket}
                onClick={() => onChange({ ...filter, bucket })}
              >
                {bucketLabel(bucket)}
              </ToggleChip>
            ))}
          </FilterGroup>
        </div>
      </FilterPopover>

      {activeCount > 0 && (
        <div className="flex flex-wrap justify-end gap-2">
          {filter.type !== "" && (
            <FilterChip
              label={typeLabel}
              removeLabel={`${strings.browse.removeFilter}: ${typeLabel}`}
              onRemove={() => onChange({ ...filter, type: "" })}
            />
          )}
          {filter.libraryId !== "" && (
            <FilterChip
              label={selectedLibrary?.name ?? filter.libraryId}
              removeLabel={`${strings.browse.removeFilter}: ${selectedLibrary?.name ?? filter.libraryId}`}
              onRemove={() => onChange({ ...filter, libraryId: "" })}
            />
          )}
          {filter.bucket !== "" && (
            <FilterChip
              label={bucketLabel(filter.bucket)}
              removeLabel={`${strings.browse.removeFilter}: ${bucketLabel(filter.bucket)}`}
              onRemove={() => onChange({ ...filter, bucket: "" })}
            />
          )}
          <button
            type="button"
            onClick={() => onChange({ type: "", libraryId: "", bucket: "" })}
            className="text-label-md text-on-surface-variant underline-offset-2 transition-colors hover:text-on-surface hover:underline"
          >
            {strings.browse.clearAll}
          </button>
        </div>
      )}
    </div>
  );
}
