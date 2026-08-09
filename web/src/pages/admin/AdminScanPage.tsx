import { HardDrive, Play } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/admin-page-layout";
import { Button } from "@/components/ui/button";
import { useLibraries } from "@/hooks/use-libraries";
import { useScanProgress, useStartScan } from "@/hooks/use-scan";
import { strings } from "@/lib/strings";

/** Scan overview — per-library status and one-click scan triggers.
 *  Live progress comes from the same SSE pipeline as the library cards. */
export function AdminScanPage() {
  const { data: libraries = [] } = useLibraries();
  const startScan = useStartScan();

  return (
    <AdminPageLayout title={strings.admin.scan.title} body={strings.admin.overview.scanBody}>
      {libraries.length === 0 ? (
        <div className="rounded-xl border border-dashed border-outline-variant px-6 py-12 text-center">
          <HardDrive className="mx-auto h-8 w-8 text-on-surface-variant" aria-hidden="true" />
          <p className="mt-2 text-body-md text-on-surface-variant">
            {strings.admin.libraries.emptyBody}
          </p>
        </div>
      ) : (
        <ul className="divide-y divide-outline-variant/30 rounded-xl border border-outline-variant/30 bg-surface-container">
          {libraries.map((library) => (
            <ScanRow key={library.id} library={library} onScan={() => startScan.mutate(library.id)} />
          ))}
        </ul>
      )}
    </AdminPageLayout>
  );
}

function ScanRow({ library, onScan }: { library: { id: string; name: string; scan_status: string }; onScan: () => void }) {
  const scanState = useScanProgress(library.id);
  const scanning = library.scan_status === "scanning" || scanState?.phase === "walk";

  return (
    <li className="flex items-center justify-between px-5 py-4">
      <div className="min-w-0">
        <p className="truncate text-sm font-medium text-on-surface">{library.name}</p>
        <p className="text-xs text-on-surface-variant">
          {scanning
            ? strings.admin.scan.scanning
            : scanState?.phase === "complete"
              ? strings.admin.scan.lastComplete
              : strings.admin.libraries.neverScanned}
        </p>
      </div>
      <Button variant="ghost" size="sm" onClick={onScan} disabled={scanning} className="gap-1.5 shrink-0">
        <Play className="h-3.5 w-3.5" aria-hidden="true" />
        {scanning ? strings.admin.scan.scanning : strings.admin.scan.runNow}
      </Button>
    </li>
  );
}
