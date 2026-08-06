import { useState } from "react";
import { CheckCircle2, Download } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog } from "@/components/ui/dialog";
import { Select } from "@/components/ui/select";
import type { components } from "@/types/api";
import { strings } from "@/lib/strings";

type ItemResponse = components["schemas"]["ItemResponse"];

export interface DownloadDialogProps {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  item: ItemResponse | null;
  qualities: { value: string; size: string }[];
  devices: string[];
  onStarted?: () => void;
}

/** Download dialog — quality + device, then starts the cache job (14). */
export function DownloadDialog({ open, onOpenChange, item, qualities, devices, onStarted }: DownloadDialogProps) {
  const [quality, setQuality] = useState("720p");
  const [device, setDevice] = useState<string>(strings.player.thisBrowser);
  const [started, setStarted] = useState(false);

  function start() {
    setStarted(true);
    onStarted?.();
    window.setTimeout(() => {
      setStarted(false);
      onOpenChange(false);
    }, 1_400);
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange} title={strings.downloads.dialogTitle}>
      {item && <p className="text-sm font-medium text-on-surface">{item.title}</p>}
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
            options={[strings.player.thisBrowser, ...devices]}
            className="w-full"
          />
        </div>
        <Button variant="accent" className="w-full gap-2" onClick={start} disabled={started}>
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
