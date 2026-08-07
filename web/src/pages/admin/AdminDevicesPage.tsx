import { useState } from "react";
import { Monitor, Smartphone, Tablet, Tv, X } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/admin-page-layout";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "@/components/ui/table";
import { useDevices } from "@/hooks/use-admin-settings";
import type { MockDevice } from "@/hooks/use-admin-settings";
import { formatRelativeTime } from "@/lib/format";
import { strings } from "@/lib/strings";

// Keyed by the typed device-kind union (mock.ts) — no cast needed at the row.
const KIND_ICON: Record<MockDevice["kind"], typeof Monitor> = {
  Chromecast: Tv,
  iOS: Smartphone,
  Android: Tablet,
  Chrome: Monitor,
};

/** Signed-in devices with revoke (12 device management). */
export function AdminDevicesPage() {
  const { data = [] } = useDevices();
  // Editable-draft copy of the (mock) server rows: local revoke edits live
  // here until the API swap routes them through the cache (ADR-038).
  const [devices, setDevices] = useState<MockDevice[]>(data);

  return (
    <AdminPageLayout title={strings.settings.devicesTitle} body={strings.settings.devicesBody}>
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>{strings.settings.devicesTitle}</TableHead>
            <TableHead>{strings.settings.lastSeen}</TableHead>
            <TableHead className="text-right">{strings.settings.revoke}</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {devices.map((device) => {
            const Icon = KIND_ICON[device.kind];
            return (
              <TableRow key={device.id}>
                <TableCell>
                  <span className="flex items-center gap-3">
                    <Icon className="h-5 w-5 text-on-surface-variant" aria-hidden="true" />
                    <span>
                      <span className="flex items-center gap-2 font-medium">
                        {device.name}
                        {device.current && <Badge variant="accent">{strings.settings.current}</Badge>}
                      </span>
                      <span className="block text-xs text-on-surface-variant">{device.kind}</span>
                    </span>
                  </span>
                </TableCell>
                <TableCell className="text-on-surface-variant">
                  {device.current ? strings.activity.now : formatRelativeTime(device.lastSeen)}
                </TableCell>
                <TableCell className="text-right">
                  <Button
                    variant="ghost"
                    size="sm"
                    className="gap-1.5"
                    onClick={() => setDevices((current) => current.filter((entry) => entry.id !== device.id))}
                  >
                    <X className="h-4 w-4" aria-hidden="true" />
                    {strings.settings.revoke}
                  </Button>
                </TableCell>
              </TableRow>
            );
          })}
        </TableBody>
      </Table>
    </AdminPageLayout>
  );
}
