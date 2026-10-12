import { useState } from "react";
import { Monitor, ShieldOff } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { EmptyState } from "@/components/ui/EmptyState";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/Table";
import { useAdminDevices, useAdminRevokeDevice } from "@/features/profile/hooks/use-devices";
import { isApiError } from "@/lib/api";
import { formatRelativeTime, isActiveNow } from "@/lib/format";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type DeviceResponse = components["schemas"]["DeviceResponse"];

/** Signed-in devices grouped by user, with a device-level revoke.
 *  Unlike the old per-session list, one browser installation shows once even
 *  after many logins. */
export function AdminDevicesPage() {
  const { data: devices = [], isPending, isError, refetch } = useAdminDevices();
  const revokeDevice = useAdminRevokeDevice();
  const [revokeTarget, setRevokeTarget] = useState<DeviceResponse | null>(null);
  const [revokeError, setRevokeError] = useState<string | null>(null);

  // Group by the unique user id; the display name is only the section label
  // (two accounts may share a display name).
  const byUser = new Map<string, { label: string; devices: DeviceResponse[] }>();
  for (const device of devices) {
    const group = byUser.get(device.user_id) ?? {
      label: device.display_name ?? device.username ?? device.user_id,
      devices: [],
    };
    group.devices.push(device);
    byUser.set(device.user_id, group);
  }

  return (
    <AdminPageLayout title={strings.admin.devices.title} body={strings.settings.devicesBody}>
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
      ) : byUser.size === 0 ? (
        <EmptyState title={strings.admin.devices.empty} />
      ) : (
        <div className="space-y-6">
          {Array.from(byUser.entries()).map(([userId, group]) => (
            <section key={userId} aria-label={group.label}>
              <h2 className="mb-2 text-headline-md font-headline-md text-on-surface">
                {group.label}
              </h2>
              <Table>
                <TableHeader>
                  <TableRow>
                    <TableHead>{strings.admin.devices.device}</TableHead>
                    <TableHead>{strings.admin.devices.lastActive}</TableHead>
                    <TableHead>{strings.admin.devices.signedIn}</TableHead>
                    <TableHead className="text-right">{strings.admin.devices.revoke}</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {group.devices.map((device) => (
                    <TableRow key={device.id}>
                      <TableCell>
                        <span className="flex items-center gap-2">
                          <Monitor className="h-4 w-4 text-on-surface-variant" aria-hidden="true" />
                          <span className="min-w-0">
                            <span className="block font-medium">
                              {device.name ?? device.label ?? device.kind}
                            </span>
                            <span className="block text-xs text-on-surface-variant">
                              {[device.platform, device.browser].filter(Boolean).join(" · ")}
                            </span>
                          </span>
                        </span>
                      </TableCell>
                      <TableCell className="text-on-surface-variant">
                        {isActiveNow(device.last_seen_at)
                          ? strings.common.activeNow
                          : formatRelativeTime(device.last_seen_at)}
                      </TableCell>
                      <TableCell>
                        <Badge variant="muted">
                          {strings.admin.devices.sessions(device.active_session_count)}
                        </Badge>
                      </TableCell>
                      <TableCell className="text-right">
                        <Button
                          variant="ghost"
                          size="sm"
                          className="gap-1.5"
                          onClick={() => setRevokeTarget(device)}
                        >
                          <ShieldOff className="h-4 w-4" aria-hidden="true" />
                          {strings.admin.devices.revoke}
                        </Button>
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            </section>
          ))}
        </div>
      )}

      <Dialog
        open={revokeTarget !== null}
        onOpenChange={(open) => {
          if (!open) setRevokeTarget(null);
        }}
        title={strings.admin.devices.revokeTitle}
        description={strings.admin.devices.revokeBody}
      >
        <div className="flex justify-end gap-3">
          <Button variant="ghost" onClick={() => setRevokeTarget(null)}>
            {strings.common.cancel}
          </Button>
          <Button
            variant="destructive"
            disabled={revokeDevice.isPending}
            onClick={() => {
              if (!revokeTarget) return;
              setRevokeError(null);
              revokeDevice.mutate(revokeTarget.id, {
                onSuccess: () => setRevokeTarget(null),
                onError: (err) =>
                  setRevokeError(isApiError(err) ? err.message : strings.common.unknownError),
              });
            }}
          >
            {strings.admin.devices.revoke}
          </Button>
        </div>
        {revokeError && (
          <p role="alert" className="text-sm text-error">
            {revokeError}
          </p>
        )}
      </Dialog>
    </AdminPageLayout>
  );
}
