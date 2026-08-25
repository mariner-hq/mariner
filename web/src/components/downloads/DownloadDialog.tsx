import { useEffect, useRef, useState } from "react";
import { CheckCircle2, Download } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Dialog } from "@/components/ui/Dialog";
import { Select } from "@/components/ui/Select";
import { BROWSER_DEVICE_ID } from "@/lib/constants";
import { itemDisplayTitle } from "@/lib/item-title";
import type { components } from "@/types/api";
import { strings } from "@/lib/strings";

type ItemResponse = components["schemas"]["ItemResponse"];

export interface DownloadDialogProps {
  /** The target item — required, so the dialog can never render title-less
   *  (ADR-036: no `open`+`null` combination; the parent mounts it per item). */
  item: ItemResponse;
  onClose: () => void;
  qualities: { value: string; size: string }[];
  devices: string[];
  onStarted?: () => void;
}

/** Download dialog — quality + device, then starts the cache job (14). The
 *  parent mounts it conditionally per item, so selections reset on remount. */
export function DownloadDialog({ item, onClose, qualities, devices, onStarted }: DownloadDialogProps) {
  const [quality, setQuality] = useState("720p");
  // Stable id for local playback — never a localized string, so the value
  // can't change meaning under i18n.
  const [device, setDevice] = useState(BROWSER_DEVICE_ID);
  const [started, setStarted] = useState(false);

  // Latest-callback ref so the completion timer below never depends on the
  // caller's inline onClose identity.
  const onCloseRef = useRef(onClose);
  useEffect(() => {
    onCloseRef.current = onClose;
  });

  // Effect-owned timer: clears on unmount and when `started` flips back.
  useEffect(() => {
    if (!started) return;
    const timeout = window.setTimeout(() => {
      setStarted(false);
      onCloseRef.current();
    }, 1_400);
    return () => window.clearTimeout(timeout);
  }, [started]);

  return (
    <Dialog open onOpenChange={(open) => { if (!open) onClose(); }} title={strings.downloads.dialogTitle}>
      <p className="text-sm font-medium text-on-surface">{itemDisplayTitle(item)}</p>
      <p className="mt-1 text-xs text-on-surface-variant">{strings.downloads.dialogBody}</p>

      <div className="mt-5 space-y-4">
        <div className="space-y-2">
          <label htmlFor="dl-quality" className="block text-label-md uppercase tracking-wider text-on-surface-variant">
            {strings.downloads.quality}
          </label>
          <Select
            id="dl-quality"
            value={quality}
            onChange={(event) => setQuality(event.target.value)}
            options={qualities.map((option) => ({ value: option.value, label: strings.downloads.qualityOption(option.value, option.size) }))}
            className="w-full"
          />
        </div>
        <div className="space-y-2">
          <label htmlFor="dl-device" className="block text-label-md uppercase tracking-wider text-on-surface-variant">
            {strings.downloads.device}
          </label>
          <Select
            id="dl-device"
            value={device}
            onChange={(event) => setDevice(event.target.value)}
            options={[{ value: BROWSER_DEVICE_ID, label: strings.player.thisBrowser }, ...devices.map((name) => ({ value: name, label: name }))]}
            className="w-full"
          />
        </div>
        <Button
          variant="accent"
          className="w-full gap-2"
          onClick={() => {
            setStarted(true);
            onStarted?.();
          }}
          disabled={started}
        >
          {started ? (
            <>
              <CheckCircle2 className="h-4 w-4" aria-hidden="true" />
              {strings.downloads.downloading}
            </>
          ) : (
            <>
              <Download className="h-4 w-4" aria-hidden="true" />
              {strings.downloads.start}
            </>
          )}
        </Button>
      </div>
    </Dialog>
  );
}
