import { Loader2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { strings } from "@/lib/strings";

/** Scanning-progress step of the setup wizard (15). */
export function ScanStep({ percent, onContinue }: { percent: number; onContinue: () => void }) {
  return (
    <div className="mt-8 space-y-4">
      <h1 className="text-headline-md font-headline-md text-on-surface">{strings.setup.scanning}</h1>
      <div className="flex items-baseline justify-between">
        <p className="text-numeral-data text-accent-sea-glass">{percent}%</p>
        <p className="text-sm text-on-surface-variant">{strings.setup.reading(Math.min(120, Math.round(percent * 1.2)), 120)}</p>
      </div>
      <Progress value={percent} className="h-2" />
      <p className="flex items-center gap-2 text-sm text-on-surface-variant">
        <Loader2 className="h-4 w-4 animate-spin text-accent-sea-glass" aria-hidden="true" />
        {strings.setup.added(142)}
      </p>
      <Button variant="accent" className="w-full" disabled={percent < 100} onClick={onContinue}>
        {strings.setup.continue}
      </Button>
    </div>
  );
}
