import type { FormEvent } from "react";
import { Search } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Input } from "@/components/ui/Input";
import { Label } from "@/components/ui/Label";
import type { RequestMediaTypeFilter } from "@/features/requests/hooks/use-requests";
import { strings } from "@/lib/strings";

const MEDIA_TYPES: { value: RequestMediaTypeFilter; label: string }[] = [
  { value: "all", label: strings.requests.allTypes },
  { value: "movie", label: strings.requests.movies },
  { value: "tv", label: strings.requests.tvShows },
];

/** Explore's type switch and submitted-query field. Purely presentational. */
export function ExploreSearchForm({
  mediaType,
  typedQuery,
  searching,
  onQueryChange,
  onTypeChange,
  onSubmit,
}: {
  mediaType: RequestMediaTypeFilter;
  typedQuery: string;
  searching: boolean;
  onQueryChange: (value: string) => void;
  onTypeChange: (value: RequestMediaTypeFilter) => void;
  onSubmit: () => void;
}) {
  function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    onSubmit();
  }

  return (
    <div className="rounded-xl border border-outline-variant/30 bg-surface-container p-4">
      <div role="group" aria-label={strings.requests.mediaType} className="flex gap-2">
        {MEDIA_TYPES.map((option) => (
          <Button
            key={option.value}
            type="button"
            size="sm"
            variant={mediaType === option.value ? "accent" : "outline"}
            aria-pressed={mediaType === option.value}
            onClick={() => onTypeChange(option.value)}
          >
            {option.label}
          </Button>
        ))}
      </div>

      <form className="mt-4 space-y-2" onSubmit={submit}>
        <Label htmlFor="request-search">{strings.requests.searchLabel}</Label>
        <div className="flex gap-2">
          <Input
            id="request-search"
            type="search"
            value={typedQuery}
            onChange={(event) => onQueryChange(event.target.value)}
            placeholder={strings.requests.searchPlaceholder}
          />
          <Button
            type="submit"
            variant="outline"
            className="shrink-0 gap-1.5"
            disabled={typedQuery.trim().length < 2 || searching}
          >
            <Search className="h-4 w-4" aria-hidden="true" />
            {searching ? strings.requests.searching : strings.requests.search}
          </Button>
        </div>
      </form>
    </div>
  );
}
