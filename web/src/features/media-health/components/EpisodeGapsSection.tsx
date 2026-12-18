import { Link } from "@tanstack/react-router";
import { RefreshCw } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type GapShow = components["schemas"]["EpisodeGapShowResponse"];

export function EpisodeGapsSection({
  shows,
  count,
  truncated,
  busyShowId,
  error,
  notice,
  onRematch,
}: {
  shows: readonly GapShow[];
  count: number;
  truncated: boolean;
  busyShowId?: string;
  error: string | null;
  notice: string | null;
  onRematch: (showId: string) => void;
}) {
  return (
    <section aria-label={strings.admin.healthReal.episodeGaps} className="space-y-3">
      <div className="flex flex-wrap items-center gap-2">
        <h2 className="text-headline-md font-headline-md text-on-surface">
          {strings.admin.healthReal.episodeGaps}
        </h2>
        <Badge variant="muted">{count}</Badge>
        <Badge variant="outline">{strings.admin.healthReal.episodeGapsExperimental}</Badge>
      </div>
      <p className="text-sm text-on-surface-variant">{strings.admin.healthReal.episodeGapsBody}</p>
      {truncated && (
        <p className="text-xs text-on-surface-variant">
          {strings.admin.healthReal.gapShowsTruncated(shows.length, count)}
        </p>
      )}
      {error && (
        <p role="alert" className="text-sm text-error">
          {error}
        </p>
      )}
      {notice && (
        <p role="status" className="text-sm text-accent-sea-glass">
          {notice}
        </p>
      )}
      {shows.length === 0 ? (
        <p className="rounded-xl border border-dashed border-outline-variant px-4 py-3 text-sm text-on-surface-variant">
          {strings.admin.healthReal.episodeGapsEmpty}
        </p>
      ) : (
        <ul className="space-y-2">
          {shows.map((show) => (
            <li
              key={show.id}
              className="rounded-xl border border-outline-variant/30 bg-surface-container p-4"
            >
              <div className="flex flex-wrap items-start justify-between gap-3">
                <div className="min-w-0 space-y-1">
                  <Link
                    to="/show/$id"
                    params={{ id: show.id }}
                    className="block truncate text-sm font-medium text-on-surface hover:underline"
                  >
                    {show.title}
                  </Link>
                  <div className="flex flex-wrap gap-1.5 text-xs text-on-surface-variant">
                    <span>{strings.admin.healthReal.gapLocal(show.local_unmatched)}</span>
                    <span>·</span>
                    <span>{strings.admin.healthReal.gapProvider(show.provider_only)}</span>
                    {show.special_gaps > 0 && (
                      <>
                        <span>·</span>
                        <span>{strings.admin.healthReal.gapSpecials(show.special_gaps)}</span>
                      </>
                    )}
                  </div>
                </div>
                <Button
                  variant="ghost"
                  size="sm"
                  className="shrink-0 gap-1"
                  aria-label={`${strings.admin.healthReal.gapRematch}: ${show.title}`}
                  aria-busy={busyShowId === show.id}
                  aria-disabled={busyShowId === show.id}
                  onClick={() => {
                    if (busyShowId !== show.id) onRematch(show.id);
                  }}
                >
                  <RefreshCw
                    className={`h-3.5 w-3.5 ${busyShowId === show.id ? "animate-spin motion-reduce:animate-none" : ""}`}
                    aria-hidden="true"
                  />
                  {busyShowId === show.id
                    ? strings.admin.healthReal.gapRematching
                    : strings.admin.healthReal.gapRematch}
                </Button>
                <span role="status" className="sr-only">
                  {busyShowId === show.id ? strings.admin.healthReal.gapRematching : ""}
                </span>
              </div>

              {(show.local_paths.length > 0 || show.provider_slots.length > 0) && (
                <details className="mt-3 text-xs text-on-surface-variant">
                  <summary className="cursor-pointer select-none hover:text-on-surface">
                    {strings.admin.healthReal.gapLocalPaths} / {strings.admin.healthReal.gapProviderSlots}
                  </summary>
                  <div className="mt-2 grid gap-3 md:grid-cols-2">
                    <div>
                      <p className="mb-1 font-medium text-on-surface">
                        {strings.admin.healthReal.gapLocalPaths}
                      </p>
                      <ul className="space-y-1">
                        {show.local_paths.map((path) => (
                          <li key={path} dir="ltr" className="break-all font-mono">
                            {path}
                          </li>
                        ))}
                        {show.local_paths_truncated && (
                          <li className="italic">{strings.admin.healthReal.gapListTruncated}</li>
                        )}
                      </ul>
                    </div>
                    <div>
                      <p className="mb-1 font-medium text-on-surface">
                        {strings.admin.healthReal.gapProviderSlots}
                      </p>
                      <ul className="space-y-1 font-mono">
                        {show.provider_slots.map((slot) => (
                          <li key={slot}>{slot}</li>
                        ))}
                        {show.provider_slots_truncated && (
                          <li className="italic">{strings.admin.healthReal.gapListTruncated}</li>
                        )}
                      </ul>
                    </div>
                  </div>
                </details>
              )}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
