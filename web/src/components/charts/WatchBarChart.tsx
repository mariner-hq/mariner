import { cssVars } from "@/lib/utils";

export interface WatchBarDatum {
  /** Stable list key (a `YYYY-MM` month, or a title id). */
  key: string;
  /** Short axis label. */
  label: string;
  /** Watched seconds in the bucket. */
  seconds: number;
}

/** Dependency-free bar chart for watch-time buckets: bars sized by share of
 *  the max, with a text list beneath so the data is never colour/height-only
 *  (the accessible twin of the chart). Layout lives in a CSS variable per the
 *  design-system convention, never an inline layout style. */
export function WatchBarChart({
  data,
  formatValue,
  ariaLabel,
}: {
  data: WatchBarDatum[];
  formatValue: (seconds: number) => string;
  ariaLabel: string;
}) {
  const max = Math.max(1, ...data.map((datum) => datum.seconds));
  return (
    <div>
      <div className="flex h-24 items-end gap-2" role="img" aria-label={ariaLabel}>
        {data.map((datum) => (
          <div
            key={datum.key}
            className="activity-bar-height flex-1 rounded-t bg-accent-sea-glass/40"
            style={cssVars({
              "--activity-bar-height": `${Math.max(4, (datum.seconds / max) * 100)}%`,
            })}
          />
        ))}
      </div>
      <ul className="mt-2 flex gap-2 text-xs text-on-surface-variant">
        {data.map((datum) => (
          <li key={datum.key} className="flex min-w-0 flex-1 flex-col items-center">
            <span className="truncate">{datum.label}</span>
            <span className="truncate">{formatValue(datum.seconds)}</span>
          </li>
        ))}
      </ul>
    </div>
  );
}
