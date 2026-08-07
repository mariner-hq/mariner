import { useEffect, useState } from "react";
import { Archive, DatabaseBackup, Loader2, RotateCcw } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/admin-page-layout";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { formatRelativeTime } from "@/lib/format";
import { useBackupState } from "@/hooks/use-admin-libraries";
import { strings } from "@/lib/strings";

/** Backup & restore wizard (11 backup restore). */
export function AdminBackupPage() {
  const { data: backup } = useBackupState();
  const [lastBackupAt, setLastBackupAt] = useState<number | null>(backup.lastBackupAt);
  const [scheduleEnabled, setScheduleEnabled] = useState(backup.scheduleEnabled);
  const [backingUp, setBackingUp] = useState(false);
  const [restoring, setRestoring] = useState(false);

  // Effect-owned timers: cleared on unmount; a repeated click can't stack two
  // competing timers (the flag flips back before the effect can re-arm).
  useEffect(() => {
    if (!backingUp) return;
    const timeout = window.setTimeout(() => {
      setBackingUp(false);
      setLastBackupAt(Math.floor(Date.now() / 1000));
    }, 1_600);
    return () => window.clearTimeout(timeout);
  }, [backingUp]);

  useEffect(() => {
    if (!restoring) return;
    const timeout = window.setTimeout(() => setRestoring(false), 1_800);
    return () => window.clearTimeout(timeout);
  }, [restoring]);

  return (
    <AdminPageLayout title={strings.admin.backups.title} body={strings.admin.overview.backupsBody}>
      <div className="grid gap-6 lg:grid-cols-2">
        <section className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
          <h2 className="flex items-center gap-2 text-headline-md font-headline-md text-on-surface">
            <Archive className="h-5 w-5 text-accent-sea-glass" aria-hidden="true" />
            {strings.admin.backups.createBackup}
          </h2>
          <p className="mt-2 text-sm text-on-surface-variant">
            {strings.admin.backups.lastBackup}: {lastBackupAt ? formatRelativeTime(lastBackupAt) : strings.admin.backups.never}
          </p>
          <Button variant="accent" className="mt-4 gap-2" onClick={() => setBackingUp(true)} disabled={backingUp}>
            {backingUp ? (
              <>
                <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
                {strings.admin.backups.creating}
              </>
            ) : (
              strings.admin.backups.createBackup
            )}
          </Button>
          <div className="mt-5 flex items-center justify-between border-t border-outline-variant/20 pt-4">
            <span className="text-sm font-medium text-on-surface">{strings.admin.backups.schedule}</span>
            <Switch checked={scheduleEnabled} onCheckedChange={setScheduleEnabled} label={strings.admin.backups.schedule} />
          </div>
        </section>

        <section className="rounded-xl border border-outline-variant/30 bg-surface-container p-5">
          <h2 className="flex items-center gap-2 text-headline-md font-headline-md text-on-surface">
            <DatabaseBackup className="h-5 w-5 text-accent-sea-glass" aria-hidden="true" />
            {strings.admin.backups.restore}
          </h2>
          <p className="mt-2 text-sm text-on-surface-variant">{strings.admin.backups.restoreHint}</p>
          <Button variant="outline" className="mt-4 gap-2" onClick={() => setRestoring(true)} disabled={restoring}>
            {restoring ? (
              <>
                <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
                {strings.admin.backups.restoreDone}
              </>
            ) : (
              <>
                <RotateCcw className="h-4 w-4" aria-hidden="true" />
                {strings.admin.backups.restoreAction}
              </>
            )}
          </Button>
        </section>
      </div>
    </AdminPageLayout>
  );
}
