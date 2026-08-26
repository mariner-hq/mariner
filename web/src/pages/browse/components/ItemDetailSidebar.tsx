import { displayLanguage, displayRegion, fileExtension, formatCodec, formatCurrency, formatProvider } from "@/lib/format";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type ItemResponse = components["schemas"]["ItemResponse"];
type TechnicalSummary = components["schemas"]["TechnicalSummaryResponse"];

export function ItemDetailSidebar({
  item,
  technical,
  year,
  runtimeMinutes,
}: {
  item: ItemResponse;
  technical: TechnicalSummary | null;
  /** Effective year (metadata or extracted from release_date). */
  year: number | null | undefined;
  /** Runtime in minutes from probe data — the file is the source of truth. */
  runtimeMinutes: number | null;
}) {
  const ratingValue =
    item.vote_average != null
      ? item.vote_count != null
        ? `${strings.detail.ratingValue(item.vote_average)} (${strings.detail.voteCount(item.vote_count)})`
        : strings.detail.ratingValue(item.vote_average)
      : null;
  const rows = [
    { label: strings.detail.year, value: year ? String(year) : null },
    { label: strings.detail.runtimeLabel, value: runtimeMinutes ? strings.detail.runtime(runtimeMinutes) : null },
    { label: strings.detail.rating, value: ratingValue },
    ...(technical
      ? [
          {
            label: strings.detail.resolution,
            value:
              technical.resolution_width && technical.resolution_height
                ? `${technical.resolution_width}×${technical.resolution_height}`
                : null,
          },
          { label: strings.detail.container, value: fileExtension(item.path) },
          { label: strings.detail.videoCodec, value: formatCodec(technical.video_codec) },
          { label: strings.detail.audioCodec, value: formatCodec(technical.audio_codec) },
        ]
      : []),
    { label: strings.detail.status, value: item.status ?? null },
    { label: strings.detail.budget, value: formatCurrency(item.budget) },
    { label: strings.detail.revenue, value: formatCurrency(item.revenue) },
    { label: strings.detail.originalLanguage, value: displayLanguage(item.original_language) },
    { label: strings.detail.originalCountry, value: displayRegion(item.original_country) },
    {
      label: strings.detail.studios,
      value: item.companies.length > 0 ? item.companies.map((c) => c.name).join(", ") : null,
    },
    { label: strings.detail.metadataProvider, value: formatProvider(item.provider) },
  ].filter((entry) => entry.value);

  return (
    <aside className="space-y-4">
      {rows.map((entry) => (
        <div key={entry.label} className="flex items-center justify-between border-b border-outline-variant/20 pb-3">
          <span className="text-label-md uppercase tracking-wider text-on-surface-variant">{entry.label}</span>
          <span className="text-body-md text-on-surface">{entry.value}</span>
        </div>
      ))}
    </aside>
  );
}
