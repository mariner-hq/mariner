import { Select } from "@/components/ui/Select";
import { FIELD_INPUT_CLASSES } from "@/lib/constants";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/** Score sources offered by the per-provider filter. The provider slug is the
 *  normalizer's registry key; labels are display-only. */
export const SCORE_PROVIDERS = [
  { value: "tmdb", label: "TMDb" },
  { value: "imdb", label: "IMDb" },
  { value: "tvdb", label: "TVDb" },
  { value: "rottentomatoes", label: "Rotten Tomatoes" },
  { value: "metacritic", label: "Metacritic" },
] as const;

/** The metric kinds a provider can report. */
export const SCORE_METRICS = [
  { value: "user_rating", label: strings.browse.scoreMetricUser },
  { value: "critic_rating", label: strings.browse.scoreMetricCritic },
  { value: "popularity", label: strings.browse.scoreMetricPopularity },
] as const;

export interface ProviderScoreValue {
  provider: string;
  metric: string;
  threshold: string;
}

/**
 * Provider + metric + threshold editor for the per-provider score filter. The
 * threshold is on the normalized 0–100 axis (the value stored per provider is
 * normalized so any source can be compared). The caller owns the operator.
 */
export function ProviderScoreControl({
  value,
  onChange,
}: {
  value: ProviderScoreValue;
  onChange: (next: ProviderScoreValue) => void;
}) {
  const provider = value.provider || SCORE_PROVIDERS[0].value;
  const metric = value.metric || SCORE_METRICS[0].value;

  return (
    <div className="flex flex-wrap items-center gap-2">
      <Select
        aria-label={strings.browse.filterProviderScore}
        value={provider}
        options={[...SCORE_PROVIDERS]}
        onChange={(event) => onChange({ ...value, provider: event.target.value })}
      />
      <Select
        aria-label={strings.browse.scoreMetricLabel}
        value={metric}
        options={[...SCORE_METRICS]}
        onChange={(event) => onChange({ ...value, metric: event.target.value })}
      />
      <input
        type="number"
        inputMode="numeric"
        min={0}
        max={100}
        aria-label={strings.browse.scoreThresholdLabel}
        value={value.threshold}
        placeholder={strings.browse.scoreThresholdLabel}
        onChange={(event) => onChange({ ...value, threshold: event.target.value })}
        className={cn(FIELD_INPUT_CLASSES, "min-w-24 flex-1")}
      />
    </div>
  );
}
