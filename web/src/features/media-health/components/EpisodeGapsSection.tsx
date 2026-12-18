import { Link } from "@tanstack/react-router";
import { ChevronRight, RefreshCw } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@/components/ui/Table";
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
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>{strings.admin.healthReal.table.show}</TableHead>
            <TableHead>{strings.admin.healthReal.gapColumnLocal}</TableHead>
            <TableHead>{strings.admin.healthReal.gapColumnProvider}</TableHead>
            <TableHead>{strings.admin.healthReal.gapColumnSpecials}</TableHead>
            <TableHead className="text-end">{strings.admin.healthReal.table.actions}</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {shows.length === 0 ? (
            <TableRow>
              <TableCell colSpan={5} className="text-center text-on-surface-variant">
                {strings.admin.healthReal.episodeGapsEmpty}
              </TableCell>
            </TableRow>
          ) : (
            shows.map((show) => (
              <ShowGapRows
                key={show.id}
                show={show}
                busy={busyShowId === show.id}
                onRematch={onRematch}
              />
            ))
          )}
        </TableBody>
      </Table>
    </section>
  );
}

function ShowGapRows({
  show,
  busy,
  onRematch,
}: {
  show: GapShow;
  busy: boolean;
  onRematch: (showId: string) => void;
}) {
  const hasDetails = show.local_paths.length > 0 || show.provider_slots.length > 0;
  return (
    <>
      <TableRow>
        <TableCell>
          <Link
            to="/show/$id"
            params={{ id: show.id }}
            className="block max-w-[20rem] truncate font-medium text-on-surface hover:underline"
            title={show.title}
          >
            {show.title}
          </Link>
        </TableCell>
        <TableCell>
          <Badge variant={show.local_unmatched > 0 ? "warning" : "muted"}>
            {show.local_unmatched}
          </Badge>
          <span className="sr-only">{strings.admin.healthReal.gapLocal(show.local_unmatched)}</span>
        </TableCell>
        <TableCell>
          <Badge variant={show.provider_only > 0 ? "warning" : "muted"}>
            {show.provider_only}
          </Badge>
          <span className="sr-only">{strings.admin.healthReal.gapProvider(show.provider_only)}</span>
        </TableCell>
        <TableCell>
          <Badge variant={show.special_gaps > 0 ? "outline" : "muted"}>
            {show.special_gaps}
          </Badge>
          <span className="sr-only">{strings.admin.healthReal.gapSpecials(show.special_gaps)}</span>
        </TableCell>
        <TableCell className="text-end">
          <Button
            variant="ghost"
            size="sm"
            className="shrink-0 gap-1"
            aria-label={`${strings.admin.healthReal.gapRematch}: ${show.title}`}
            aria-busy={busy}
            aria-disabled={busy}
            onClick={() => {
              if (!busy) onRematch(show.id);
            }}
          >
            <RefreshCw
              className={`h-3.5 w-3.5 ${busy ? "animate-spin motion-reduce:animate-none" : ""}`}
              aria-hidden="true"
            />
            {busy ? strings.admin.healthReal.gapRematching : strings.admin.healthReal.gapRematch}
          </Button>
          <span role="status" className="sr-only">
            {busy ? strings.admin.healthReal.gapRematching : ""}
          </span>
        </TableCell>
      </TableRow>
      {hasDetails && (
        <TableRow>
          <TableCell colSpan={5} className="p-0 first:font-normal">
            <details className="group">
              <summary className="flex cursor-pointer list-none items-center gap-1.5 px-5 py-2.5 text-xs text-on-surface-variant hover:text-on-surface [&::-webkit-details-marker]:hidden">
                <ChevronRight
                  className="h-3.5 w-3.5 shrink-0 transition-transform group-open:rotate-90"
                  aria-hidden="true"
                />
                {strings.admin.healthReal.gapLocalPaths} / {strings.admin.healthReal.gapProviderSlots}
              </summary>
              <div className="grid gap-4 border-t border-outline-variant/25 bg-surface-container-high/40 px-5 py-4 text-xs md:grid-cols-2">
                <div>
                  <p className="mb-1.5 font-medium text-on-surface">
                    {strings.admin.healthReal.gapLocalPaths}
                  </p>
                  <ul className="space-y-1 text-on-surface-variant">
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
                  <p className="mb-1.5 font-medium text-on-surface">
                    {strings.admin.healthReal.gapProviderSlots}
                  </p>
                  <ul className="space-y-1 font-mono text-on-surface-variant">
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
          </TableCell>
        </TableRow>
      )}
    </>
  );
}
