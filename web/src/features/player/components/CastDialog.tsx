import { memo } from "react";
import { Laptop, Phone, Play, Speaker, Tv } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { Dialog } from "@/components/ui/Dialog";
import { BROWSER_DEVICE_ID } from "@/lib/constants";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

/** A cast target on the network (the local browser or a TV/speaker/phone). */
export interface CastDevice {
  id: string;
  name: string;
  kind: "browser" | "tv" | "speaker" | "phone";
  status: "playing" | "ready";
}

export interface CastDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  devices: CastDevice[];
  activeDeviceId: string;
  onSelect: (device: CastDevice) => void;
  /** Switch playback back to the local browser (no device row exists for it). */
  onSelectBrowser: () => void;
}

const KIND_ICON = {
  browser: Laptop,
  tv: Tv,
  speaker: Speaker,
  phone: Phone,
} as const;

/** Cast-to-device picker (07 cast to device). Local playback is the top row
 *  and stays selectable, so a cast target can always be un-chosen. */
export const CastDialog = memo(function CastDialog({
  open,
  onOpenChange,
  devices,
  activeDeviceId,
  onSelect,
  onSelectBrowser,
}: CastDialogProps) {
  const active = devices.find((device) => device.id === activeDeviceId);
  const browserActive = activeDeviceId === BROWSER_DEVICE_ID;

  return (
    <Dialog open={open} onOpenChange={onOpenChange} title={strings.player.castTitle}>
      <section aria-label={strings.player.currentPlayback}>
        <p className="text-label-md uppercase tracking-wider text-on-surface-variant">{strings.player.currentPlayback}</p>
        <button
          type="button"
          onClick={onSelectBrowser}
          className="mt-2 flex w-full items-center gap-3 rounded-lg border border-outline-variant/40 bg-surface-container p-3 text-left transition-colors hover:border-accent-sea-glass"
        >
          <Laptop className="h-5 w-5 text-accent-sea-glass" aria-hidden="true" />
          <span className="flex-1 text-sm text-on-surface">{strings.player.thisBrowser}</span>
          <Badge variant={browserActive ? "accent" : "muted"}>
            {browserActive ? (
              <>
                <Play className="h-3 w-3 fill-current" aria-hidden="true" />
                {strings.player.playing}
              </>
            ) : (
              strings.player.readyToCast
            )}
          </Badge>
        </button>
      </section>

      <section className="mt-6" aria-label={strings.player.availableDevices}>
        <p className="text-label-md uppercase tracking-wider text-on-surface-variant">{strings.player.availableDevices}</p>
        <ul className="mt-2 space-y-1">
          {devices.map((device) => {
            const Icon = KIND_ICON[device.kind];
            const selected = device.id === activeDeviceId;
            // A device is "playing" when it's this session's target OR when it
            // is already streaming on another client (status from the server).
            const playing = selected || device.status === "playing";
            return (
              <li key={device.id}>
                <button
                  type="button"
                  onClick={() => onSelect(device)}
                  className={cn(
                    "flex w-full items-center gap-3 rounded-lg px-3 py-2.5 text-left transition-colors",
                    selected ? "bg-secondary-container text-on-secondary-container" : "hover:bg-surface-container",
                  )}
                >
                  <Icon className="h-5 w-5 text-on-surface-variant" aria-hidden="true" />
                  <span className="flex-1 text-sm text-on-surface">{device.name}</span>
                  <Badge variant={playing ? "accent" : "muted"}>
                    {playing ? strings.player.playing : strings.player.readyToCast}
                  </Badge>
                </button>
              </li>
            );
          })}
        </ul>
        {active && !browserActive && (
          <p className="mt-4 text-xs text-on-surface-variant">{strings.player.watchingOn(active.name)}</p>
        )}
      </section>
    </Dialog>
  );
});
