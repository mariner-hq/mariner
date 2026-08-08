import { AlertCircle, Loader2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { isScanMeasurementComplete, type AggregateScanProgress } from "@/hooks/use-scan";
import { strings } from "@/lib/strings";

/**
 * The guided scan step of the setup wizard (P11.3/P15.3): one bar, a plain-
 * language phase line that maps to the real pipeline phase, live counters, and
 * a calm failure summary. Driven entirely by the aggregated `ScanProgressState`
 * reduced from SSE scan events — no simulated ticker (MAR-101).
 */
export function ScanStep({
  state,
  startFailures,
  cancelling,
  onCancel,
  onContinue,
}: {
  state: AggregateScanProgress;
  /** Server messages for scans that could not be started. */
  startFailures: string[];
  cancelling: boolean;
  onCancel: () => void;
  onContinue: () => void;
}) {
  const { phase } = state;
  const complete = phase === "complete";
  // Probe/enrichment may drain to 100% while the pipeline still runs (e.g.
  // trickplay sprite generation publishes no events) — don't claim "done"
  // until scan.completed arrives; show "Almost done…" instead.
  const measurementComplete = !complete && isScanMeasurementComplete(state);
  const probeTotal = state.probeTotal ?? 0;
  const enrichTotal = state.enrichTotal ?? 0;
  const percent = complete
    ? 100
    : phase === "probe" && probeTotal > 0
      ? Math.round(((state.probeDone ?? 0) / probeTotal) * 100)
      : phase === "enrich" && enrichTotal > 0
        ? Math.round(((state.enrichDone ?? 0) / enrichTotal) * 100)
        : 0;
  // The walk has no denominator — an animated sweep instead of a measured fill.
  const indeterminate =
    !complete && (phase === "idle" || phase === "walk" || phase === "finishing" || measurementComplete);

  const phaseLine =
    phase === "complete"
      ? strings.setup.phaseComplete
      : phase === "finishing" || measurementComplete
        ? strings.setup.phaseAlmostDone
        : phase === "walk"
          ? strings.setup.phaseFinding(state.filesFound ?? 0)
          : phase === "probe"
            ? strings.setup.phaseReading(state.probeDone ?? 0, probeTotal)
            : phase === "enrich"
              ? strings.setup.phaseFetching(state.enrichDone ?? 0, enrichTotal)
              : strings.setup.phasePreparing;

  const issues = state.issues ?? 0;
  const enrichFailures = state.enrichmentFailures ?? 0;
  const hasFailures = issues > 0 || enrichFailures > 0 || startFailures.length > 0;

  return (
    <div className="mt-8 space-y-4">
      <h1 className="text-headline-md font-headline-md text-on-surface">{strings.setup.scanning}</h1>
      <div className="flex items-baseline justify-between gap-2">
        <p className="flex items-center gap-2 text-sm text-on-surface-variant">
          {!complete && <Loader2 className="h-4 w-4 animate-spin text-accent-sea-glass" aria-hidden="true" />}
          {phaseLine}
        </p>
        {!indeterminate && <p className="text-numeral-data text-accent-sea-glass">{percent}%</p>}
      </div>
      <Progress value={percent} indeterminate={indeterminate} className="h-2" />

      {complete && <p className="text-sm text-on-surface">{strings.setup.scanSummary(state.itemsAdded ?? 0)}</p>}

      {hasFailures && (
        <ul className="space-y-1.5 rounded-lg border border-outline-variant/30 bg-surface-container px-4 py-3 text-sm text-on-surface-variant">
          {issues > 0 && (
            <li className="flex items-center gap-2">
              <AlertCircle className="h-4 w-4 shrink-0 text-error" aria-hidden="true" />
              {strings.setup.issuesSummary(issues)}
            </li>
          )}
          {enrichFailures > 0 && (
            <li className="flex items-center gap-2">
              <AlertCircle className="h-4 w-4 shrink-0 text-error" aria-hidden="true" />
              {strings.setup.enrichFailuresSummary(enrichFailures)}
            </li>
          )}
          {startFailures.map((message) => (
            <li key={message} className="flex items-center gap-2">
              <AlertCircle className="h-4 w-4 shrink-0 text-error" aria-hidden="true" />
              {strings.setup.scanStartFailed(message)}
            </li>
          ))}
        </ul>
      )}

      {complete ? (
        <Button variant="accent" className="w-full" onClick={onContinue}>
          {strings.setup.continue}
        </Button>
      ) : (
        <Button variant="ghost" className="w-full" onClick={onCancel} disabled={cancelling}>
          {cancelling ? strings.setup.cancellingScan : strings.setup.cancelScan}
        </Button>
      )}
    </div>
  );
}
