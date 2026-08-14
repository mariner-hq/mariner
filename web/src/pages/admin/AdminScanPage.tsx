import { AlertCircle, HardDrive, Play } from "lucide-react";
import { useState } from "react";
import { AdminPageLayout } from "@/components/admin/admin-page-layout";
import { Button } from "@/components/ui/button";
import { LoadingState } from "@/components/ui/loading-state";
import { useLibraries } from "@/hooks/use-libraries";
import { isBackgroundProcessing, useScanProgress, useStartScan } from "@/hooks/use-scan";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type LibraryResponse = components["schemas"]["LibraryResponse"];

/** Scan overview — per-library status and one-click scan triggers.
 *  Live progress comes from the same SSE pipeline as the library cards. */
export function AdminScanPage() {
  const { data: libraries = [], isPending } = useLibraries({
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

  return (
    <AdminPageLayout title={strings.admin.scan.title} body={strings.admin.overview.scanBody}>
      {isPending ? (
        <LoadingState label={strings.common.loading} />
      ) : libraries.length === 0 ? (
        <div className="rounded-xl border border-dashed border-outline-variant px-6 py-12 text-center">
          <HardDrive className="mx-auto h-8 w-8 text-on-surface-variant" aria-hidden="true" />
          <p className="mt-2 text-body-md text-on-surface-variant">
            {strings.admin.libraries.emptyBody}
          </p>
        </div>
      ) : (
        <ul className="divide-y divide-outline-variant/30 rounded-xl border border-outline-variant/30 bg-surface-container">
          {libraries.map((library) => (
            <ScanRow key={library.id} library={library} />
          ))}
        </ul>
      )}
    </AdminPageLayout>
  );
}

function ScanRow({ library }: { library: LibraryResponse }) {
  const startScan = useStartScan();
  const ticker = useScanProgress(library.id);
  const [error, setError] = useState<string | null>(null);

  const scanning = library.scan_status === "scanning" || ticker?.phase === "walk";
  const processing =
    library.enrichment_status === "running" || library.probe_status === "running";
  // Same rule as the card (Step 9): walk + API background phase + ticker-
  // reported background work (trickplay included via the ticker). The server
  // 409 (rendered below via onError) is the backstop for the sub-second
  // cold-mount window. NB: `ticker` is undefined on a fresh mount.
  const disabled = scanning || processing || isBackgroundProcessing(ticker ?? {});

  return (
    <li className="flex items-center justify-between px-5 py-4">
      <div className="min-w-0">
        <p className="truncate text-sm font-medium text-on-surface">{library.name}</p>
        <p className="text-xs text-on-surface-variant">
          {scanning || processing
            ? strings.admin.scan.scanning
            : library.last_scan_at != null
              ? strings.admin.scan.lastComplete
              : strings.admin.libraries.neverScanned}
        </p>
        {error && (
          <p role="alert" className="mt-1 flex items-center gap-1.5 text-xs text-error">
            <AlertCircle className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            {error}
          </p>
        )}
      </div>
      <Button
        variant="ghost"
        size="sm"
        disabled={disabled}
        className="gap-1.5 shrink-0"
        onClick={() => {
          setError(null);
          startScan.mutate(library.id, {
            onError: (err) => setError(isApiError(err) ? err.message : strings.common.unknownError),
          });
        }}
      >
        <Play className="h-3.5 w-3.5" aria-hidden="true" />
        {disabled ? strings.admin.scan.scanning : strings.admin.scan.runNow}
      </Button>
    </li>
  );
}
