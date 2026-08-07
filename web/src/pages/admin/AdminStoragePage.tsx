import { useEffect, useState } from "react";
import { ArrowLeft, Check, FolderSync, HardDrive, HeartPulse, Loader2 } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/admin-page-layout";
import { FIELD_INPUT_CLASSES as adminInputClasses } from "@/lib/constants";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { formatBytes, formatRelativeTime } from "@/lib/format";
import { useAdminLibraries, useStorageHealth } from "@/hooks/use-admin-libraries";
import { strings } from "@/lib/strings";

/** Storage & health dashboard + migration helper (11 storage health/migration). */
export function AdminStoragePage() {
  const { data: libraries = [] } = useAdminLibraries();
  const { data: storageHealth } = useStorageHealth();
  const usedPct = (storageHealth.usedBytes / storageHealth.totalBytes) * 100;
  const [newPath, setNewPath] = useState<string>(strings.admin.storage.pathPlaceholder);
  const [migrating, setMigrating] = useState(false);
  const [migrationPercent, setMigrationPercent] = useState(0);
  const [migrated, setMigrated] = useState(false);
  const [healthChecked, setHealthChecked] = useState(false);

  // Simulated migration: ticker owned by an effect (stops on unmount), then
  // flips to the done state at 100%.
  useEffect(() => {
    if (!migrating) return;
    const interval = window.setInterval(() => {
      setMigrationPercent((value) => Math.min(100, value + 7));
    }, 240);
    return () => window.clearInterval(interval);
  }, [migrating]);

  useEffect(() => {
    if (migrationPercent >= 100) {
      setMigrating(false);
      setMigrated(true);
    }
  }, [migrationPercent]);

  function startMigration() {
    setMigrated(false);
    setMigrationPercent(0);
    setMigrating(true);
  }

  return (
    <AdminPageLayout title={strings.admin.storage.title} body={strings.admin.overview.storageBody}>
      <div className="grid gap-6 lg:grid-cols-2">
        <section className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
          <h2 className="flex items-center gap-2 text-headline-md font-headline-md text-on-surface">
            <HardDrive className="h-5 w-5 text-accent-sea-glass" aria-hidden="true" />
            {strings.admin.storage.used}
          </h2>
          <div className="mt-4 flex items-baseline justify-between">
            <p className="text-headline-lg font-headline-lg text-on-surface">{formatBytes(storageHealth.usedBytes)}</p>
            <p className="text-label-md text-on-surface-variant">
              {strings.admin.storage.free}: {formatBytes(storageHealth.totalBytes - storageHealth.usedBytes)}
            </p>
          </div>
          <Progress value={usedPct} className="mt-3 h-2.5" variant={usedPct > 90 ? "destructive" : "accent"} />
          <ul className="mt-5 space-y-3">
            {storageHealth.perLibrary.map((entry) => {
              const library = libraries.find((lib) => lib.id === entry.libraryId);
              return (
                <li key={entry.libraryId} className="flex items-center justify-between text-sm">
                  <span className="text-on-surface">{library?.name}</span>
                  <span className="text-numeral-data text-on-surface-variant">{formatBytes(entry.bytes)}</span>
                </li>
              );
            })}
          </ul>
          <div className="mt-5 border-t border-outline-variant/20 pt-4">
            <div className="flex items-center justify-between">
              <span className="flex items-center gap-2 text-sm text-on-surface-variant">
                <HeartPulse className="h-4 w-4 text-accent-sea-glass" aria-hidden="true" />
                {strings.admin.storage.health}
              </span>
              <Button variant="outline" size="sm" onClick={() => setHealthChecked(true)}>
                {strings.admin.storage.runCheck}
              </Button>
            </div>
            <p className="mt-2 text-xs text-on-surface-variant">
              {strings.admin.storage.lastCheck}: {formatRelativeTime(storageHealth.lastCheck)}
              {healthChecked && <span className="ml-2 flex items-center gap-1 text-accent-sea-glass"><Check className="h-3 w-3" aria-hidden="true" />{strings.admin.storage.allHealthy}</span>}
            </p>
          </div>
        </section>

        <section className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
          <h2 className="flex items-center gap-2 text-headline-md font-headline-md text-on-surface">
            <FolderSync className="h-5 w-5 text-accent-sea-glass" aria-hidden="true" />
            {strings.admin.storage.migration}
          </h2>
          <p className="mt-2 text-sm text-on-surface-variant">{strings.admin.storage.migrationBody}</p>
          <label htmlFor="migration-path" className="mt-4 block text-label-md uppercase tracking-wider text-on-surface-variant">
            {strings.admin.storage.newPath}
          </label>
          <div className="mt-2 flex items-center gap-2">
            <ArrowLeft className="h-4 w-4 shrink-0 text-on-surface-variant" aria-hidden="true" />
            <input id="migration-path" value={newPath} onChange={(event) => setNewPath(event.target.value)} className={adminInputClasses} />
          </div>
          <Button variant="accent" className="mt-4 gap-2" onClick={startMigration} disabled={migrating || migrated}>
            {migrating ? (
              <>
                <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
                {strings.admin.storage.migrating}
              </>
            ) : migrated ? (
              <>
                <Check className="h-4 w-4" aria-hidden="true" />
                {strings.admin.storage.done}
              </>
            ) : (
              strings.admin.storage.migrate
            )}
          </Button>
          {migrating && (
            <div className="mt-4 space-y-2">
              <Progress value={migrationPercent} className="h-2" />
              <p className="text-right text-numeral-data text-accent-sea-glass">{migrationPercent}%</p>
            </div>
          )}
        </section>
      </div>
    </AdminPageLayout>
  );
}
