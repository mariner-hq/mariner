import { Select } from "@/components/ui/Select";
import { FIELD_INPUT_CLASSES } from "@/lib/constants";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/** Each source pairs with the one metric it persists (TMDb's `vote_average`,
 *  TVDb's relevance `score`); any other pairing filters to an empty result set. */
export const SCORE_PROVIDERS = [
  { value: "tmdb", label: strings.browse.scoreProviderTmdb },
  { value: "tvdb", label: strings.browse.scoreProviderTvdb },
] as const;

const METRICS_BY_PROVIDER: Partial<Record<string, readonly { value: string; label: string }[]>> = {
  tmdb: [{ value: "user_rating", label: strings.browse.scoreMetricUser }],
  tvdb: [{ value: "popularity", label: strings.browse.scoreMetricPopularity }],
};

export interface ProviderScoreValue {
  provider: string;
  metric: string;
  threshold: string;
}

/**
 * Provider/metric/threshold editor; the threshold is on the normalized 0–100 axis.
 * A stored rule's legacy metric stays in the list (never silently dropped).
 */
export function ProviderScoreControl({
  value,
  onChange,
  operator = "gte",
}: {
  value: ProviderScoreValue;
  onChange: (next: ProviderScoreValue) => void;
  operator?: "gt" | "gte" | "lt" | "lte";
}) {
  const provider = value.provider || SCORE_PROVIDERS[0].value;
  const providerOptions = SCORE_PROVIDERS.some((option) => option.value === provider)
    ? [...SCORE_PROVIDERS]
    : [...SCORE_PROVIDERS, { value: provider, label: provider }];
  const baseMetrics = METRICS_BY_PROVIDER[provider] ?? [];
  const metrics = baseMetrics.some((metric) => metric.value === value.metric)
    ? baseMetrics
    : value.metric
      ? [...baseMetrics, { value: value.metric, label: value.metric }]
      : baseMetrics;
  const thresholdLabel =
    operator === "lt" || operator === "lte"
      ? strings.browse.scoreThresholdMaxLabel
      : strings.browse.scoreThresholdLabel;

  return (
    <div className="flex flex-wrap items-center gap-2">
      <Select
        aria-label={strings.browse.filterProviderScore}
        value={provider}
        options={providerOptions}
        onChange={(event) => {
          const nextProvider = event.target.value;
          const nextMetric = METRICS_BY_PROVIDER[nextProvider]?.[0]?.value ?? value.metric;
          onChange({ ...value, provider: nextProvider, metric: nextMetric });
        }}
      />
      <Select
        aria-label={strings.browse.scoreMetricLabel}
        value={value.metric || (metrics.length > 0 ? metrics[0].value : "")}
        options={[...metrics]}
        onChange={(event) => onChange({ ...value, metric: event.target.value })}
      />
      <input
        type="number"
        inputMode="numeric"
        min={0}
        max={100}
        aria-label={thresholdLabel}
        value={value.threshold}
        placeholder={thresholdLabel}
        onChange={(event) => onChange({ ...value, threshold: event.target.value })}
        className={cn(FIELD_INPUT_CLASSES, "min-w-24 flex-1")}
      />
    </div>
  );
}
