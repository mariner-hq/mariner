import { Label } from "@/components/ui/Label";
import { Select } from "@/components/ui/Select";
import { strings } from "@/lib/strings";
import {
  parsePendingBucket,
  parsePendingType,
  type PendingFilter,
} from "../lib/media-health";

export interface PendingFilterOption {
  id: string;
  name: string;
}

export function PendingFilters({
  filter,
  libraries,
  onChange,
}: {
  filter: PendingFilter;
  libraries: readonly PendingFilterOption[];
  onChange: (next: PendingFilter) => void;
}) {
  return (
    <div className="flex flex-wrap items-end gap-3">
      <div className="space-y-1">
        <Label htmlFor="pending-type">{strings.admin.healthReal.filters.type}</Label>
        <Select
          id="pending-type"
          value={filter.type}
          onChange={(event) => onChange({ ...filter, type: parsePendingType(event.target.value) })}
          options={[
            { value: "", label: strings.admin.healthReal.filters.allTypes },
            { value: "movie", label: strings.admin.healthReal.filters.movies },
            { value: "tv", label: strings.admin.healthReal.filters.tvShows },
          ]}
          className="w-40"
        />
      </div>
      <div className="space-y-1">
        <Label htmlFor="pending-library">{strings.admin.healthReal.filters.library}</Label>
        <Select
          id="pending-library"
          value={filter.libraryId}
          onChange={(event) => onChange({ ...filter, libraryId: event.target.value })}
          options={[
            { value: "", label: strings.admin.healthReal.filters.allLibraries },
            ...libraries.map((library) => ({ value: library.id, label: library.name })),
          ]}
          className="w-48"
        />
      </div>
      <div className="space-y-1">
        <Label htmlFor="pending-bucket">{strings.admin.healthReal.filters.bucket}</Label>
        <Select
          id="pending-bucket"
          value={filter.bucket}
          onChange={(event) =>
            onChange({ ...filter, bucket: parsePendingBucket(event.target.value) })
          }
          options={[
            { value: "", label: strings.admin.healthReal.filters.allBuckets },
            { value: "missing", label: strings.admin.healthReal.bucketMissing },
            { value: "needs_review", label: strings.admin.healthReal.bucketNeedsReview },
            { value: "fallback", label: strings.admin.healthReal.bucketFallback },
          ]}
          className="w-52"
        />
      </div>
    </div>
  );
}
