import { Laptop, Phone, Play, Speaker, Tv, Volume2 } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Dialog } from "@/components/ui/dialog";
import type { PlayerCastDevice } from "@/lib/mock";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

export interface CastDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  devices: PlayerCastDevice[];
  activeDeviceId: string;
  onSelect: (device: PlayerCastDevice) => void;
}

const KIND_ICON = {
  browser: Laptop,
  tv: Tv,
  speaker: Speaker,
  phone: Phone,
} as const;

/** Cast-to-device picker (07 cast to device). */
export function CastDialog({ open, onOpenChange, devices, activeDeviceId, onSelect }: CastDialogProps) {
  const active = devices.find((device) => device.id === activeDeviceId);

  return (
    <Dialog open={open} onOpenChange={onOpenChange} title={strings.player.castTitle}>
      <section aria-label={strings.player.currentPlayback}>
        <p className="text-label-md uppercase tracking-wider text-on-surface-variant">{strings.player.currentPlayback}</p>
        <div className="mt-2 flex items-center gap-3 rounded-lg border border-outline-variant/40 bg-surface-container p-3">
          <Laptop className="h-5 w-5 text-accent-sea-glass" aria-hidden="true" />
          <span className="flex-1 text-sm text-on-surface">{strings.player.thisBrowser}</span>
          <Badge variant="accent">
            <Play className="h-3 w-3 fill-current" aria-hidden="true" />
            {strings.player.playing}
          </Badge>
        </div>
      </section>

      <section className="mt-6" aria-label={strings.player.availableDevices}>
        <p className="text-label-md uppercase tracking-wider text-on-surface-variant">{strings.player.availableDevices}</p>
        <ul className="mt-2 space-y-1">
          {devices
            .filter((device) => device.id !== activeDeviceId)
            .map((device) => {
              const Icon = KIND_ICON[device.kind];
              return (
                <li key={device.id}>
                  <button
                    type="button"
                    onClick={() => onSelect(device)}
                    className="flex w-full items-center gap-3 rounded-lg px-3 py-2.5 text-left transition-colors hover:bg-surface-container"
                  >
                    <Icon className="h-5 w-5 text-on-surface-variant" aria-hidden="true" />
                    <span className="flex-1 text-sm text-on-surface">{device.name}</span>
                    <span className={cn("flex items-center gap-1 text-xs text-on-surface-variant")}>
                      <Volume2 className="h-3.5 w-3.5" aria-hidden="true" />
                      {strings.player.readyToCast}
                    </span>
                  </button>
                </li>
              );
            })}
        </ul>
        {active && (
          <p className="mt-4 text-xs text-on-surface-variant">
            {strings.player.watchingOn(active.name)}
          </p>
        )}
      </section>
    </Dialog>
  );
}
