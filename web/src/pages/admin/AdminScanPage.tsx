import { AlertCircle, Image, Loader2 } from "lucide-react";
import { useState } from "react";
import { useSearch } from "@tanstack/react-router";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Button } from "@/components/ui/Button";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { Table, TableBody, TableHead, TableHeader, TableRow } from "@/components/ui/Table";
import { useGenerateTrickplay } from "@/hooks/use-trickplay-generate";
import { useLibrarySchedules } from "@/hooks/use-library-schedules";
import { useLibraries } from "@/hooks/use-libraries";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import { ScanRow } from "@/pages/admin/scan/ScanRow";
import { ScheduleDialog } from "@/pages/admin/scan/ScheduleDialog";
import type { components } from "@/types/api";

/** Scan overview — per-library status as a plain table, one-click scan
 *  triggers, and a schedule editor. Live progress comes from the same SSE
 *  pipeline as the library cards. */
export function AdminScanPage() {
  const { data: libraries = [], isPending, isError, refetch } = useLibraries({
    // Same polling rule as the cards: keep the API fresh while any walk or
    // background run is active (server authority, Step 9).
    refetchInterval: (query) =>
      query.state.data?.some(
        (l) =>
          l.scan_status === "scanning" ||
          l.enrichment_status === "running" ||
          l.probe_status === "running",
      )
        ? 3000
        : false,
  });
  const {
    data: schedules = [],
    isError: schedulesError,
    refetch: refetchSchedules,
  } = useLibrarySchedules();
  // Deep link from the Libraries page's per-library Schedule button:
  // /admin/scan?library={id}&schedule=1 auto-opens that library's schedule
  // dialog on mount (validated by adminScanRoute).
  const search = useSearch({ from: "/auth-guard/shell/admin/scan" });
  const [scheduleLibraryId, setScheduleLibraryId] = useState<string | null>(() => {
    if (search.schedule && search.library) {
      return search.library;
    }
    return null;
  });

  const scheduleFor = (libraryId: string) => schedules.find((schedule) => schedule.library_id === libraryId);

  // The "generate missing thumbnails now" pass across every library — the
  // admin catch-up action. Only offered when at least one library has
  // trickplay enabled (otherwise the sweep would always find nothing).
  const generateTrickplay = useGenerateTrickplay();
  const [trickplayError, setTrickplayError] = useState<string | null>(null);
  const [trickplayReport, setTrickplayReport] = useState<
    components["schemas"]["TrickplayGenerateResponse"] | null
  >(null);
  const anyTrickplayEnabled = libraries.some((library) => library.trickplay_enabled);

  return (
    <AdminPageLayout title={strings.admin.scan.title} body={strings.admin.overview.scanBody}>
      {isPending ? (
        <PageSkeleton shape="table" />
      ) : isError ? (
        <ErrorState
          title={strings.error.generic}
          action={
            <Button variant="outline" onClick={() => void refetch()}>
              {strings.error.retry}
            </Button>
          }
        />
      ) : libraries.length === 0 ? (
        <EmptyState title={strings.admin.libraries.emptyTitle} body={strings.admin.libraries.emptyBody} />
      ) : (
        <>
          {anyTrickplayEnabled && (
            <div className="mb-4 flex items-center gap-3">
              <Button
                variant="outline"
                size="sm"
                disabled={generateTrickplay.isPending}
                className="gap-1.5"
                onClick={() => {
                  setTrickplayError(null);
                  setTrickplayReport(null);
                  generateTrickplay.mutate(undefined, {
                    onError: (err) =>
                      setTrickplayError(
                        isApiError(err) ? err.message : strings.common.unknownError,
                      ),
                    onSuccess: (report) => setTrickplayReport(report),
                  });
                }}
              >
                {generateTrickplay.isPending ? (
                  <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" />
                ) : (
                  <Image className="h-3.5 w-3.5" aria-hidden="true" />
                )}
                {strings.admin.scan.generateMissingThumbnails}
              </Button>
              {trickplayError && (
                <span role="alert" className="flex items-center gap-1.5 text-xs text-error">
                  <AlertCircle className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                  {trickplayError}
                </span>
              )}
              {trickplayReport && !trickplayError && (
                <span className="text-xs text-on-surface-variant">
                  {trickplayReport.total_pending === 0
                    ? strings.admin.scan.thumbnailsUpToDate
                    : strings.admin.scan.thumbnailsQueued(
                        trickplayReport.enqueued,
                        trickplayReport.dropped,
                        trickplayReport.total_pending,
                      )}
                </span>
              )}
            </div>
          )}
          <Table>
            <TableHeader>
              <TableRow>
                <TableHead>{strings.admin.nav.libraries}</TableHead>
                <TableHead>{strings.admin.scan.status}</TableHead>
                <TableHead>{strings.admin.schedules.title}</TableHead>
                <TableHead className="text-right">{strings.admin.scan.actions}</TableHead>
              </TableRow>
            </TableHeader>
            <TableBody>
              {libraries.map((library) => (
                <ScanRow
                  key={library.id}
                  library={library}
                  schedule={scheduleFor(library.id)}
                  onOpenSchedule={() => setScheduleLibraryId(library.id)}
                />
              ))}
            </TableBody>
          </Table>
          {schedulesError && (
            <p className="mt-3 flex items-center gap-1.5 text-xs text-error">
              <AlertCircle className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
              <span className="flex items-center gap-2">
                {strings.common.unknownError}
                <Button variant="ghost" size="sm" onClick={() => void refetchSchedules()}>
                  {strings.error.retry}
                </Button>
              </span>
            </p>
          )}
        </>
      )}

      {scheduleLibraryId !== null && (
        <ScheduleDialog
          libraryId={scheduleLibraryId}
          libraryName={libraries.find((library) => library.id === scheduleLibraryId)?.name ?? ""}
          schedule={scheduleFor(scheduleLibraryId)}
          onClose={() => setScheduleLibraryId(null)}
        />
      )}
    </AdminPageLayout>
  );
}
