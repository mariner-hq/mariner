import { AlertCircle, Loader2 } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Progress } from "@/components/ui/progress";
import { Tooltip } from "@/components/ui/tooltip";
import { type AggregateScanProgress } from "@/hooks/use-scan";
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
  const trickplayActive =
    (state.trickplayQueued ?? 0) > 0 &&
    (state.trickplayDone ?? 0) < (state.trickplayTotal ?? state.trickplayQueued ?? 0);
  const complete = phase === "complete" && !trickplayActive;
  const ready = phase === "complete" || phase === "probe" || phase === "enrich" || phase === "finishing";
  const probeTotal = state.probeTotal ?? 0;
  const enrichTotal = state.enrichTotal ?? 0;
  const trickplayTotal = state.trickplayTotal ?? state.trickplayQueued ?? 0;

  // Per-stage percentage — restarts at zero for each pipeline phase.
  const percent = complete
    ? 100
    : trickplayActive && trickplayTotal > 0
      ? Math.round(((state.trickplayDone ?? 0) / trickplayTotal) * 100)
      : phase === "probe" && probeTotal > 0
        ? Math.round(((state.probeDone ?? 0) / probeTotal) * 100)
        : phase === "enrich" && enrichTotal > 0
          ? Math.round(((state.enrichDone ?? 0) / enrichTotal) * 100)
          : 0;

  // Walk has no denominator — animated sweep.
  const indeterminate = !complete && (phase === "idle" || phase === "walk");

  // Same title throughout; description changes per stage.
  const phaseLine = complete
    ? strings.setup.phaseComplete
    : trickplayActive
      ? strings.setup.trickplayGenerating(state.trickplayDone ?? 0, trickplayTotal)
      : phase === "walk"
        ? strings.setup.phaseFinding(state.filesFound ?? 0)
        : phase === "probe"
          ? strings.setup.phaseReading(state.probeDone ?? 0, probeTotal)
          : phase === "enrich"
            ? strings.setup.phaseFetching(state.enrichDone ?? 0, enrichTotal)
            : phase === "finishing"
              ? strings.setup.phaseAlmostDone
              : strings.setup.phasePreparing;

  const issues = state.issues ?? 0;
  const enrichFailures = state.enrichmentFailures ?? 0;
  const enrichFailedPaths = state.enrichmentFailedPaths;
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

      {/* Live summary — updates with every event, visible from the first count. */}
      <p className="flex items-center gap-2 text-sm text-on-surface">
        <span className="h-2 w-2 rounded-full bg-accent-sea-glass" />
        {strings.setup.scanSummaryUnified(
          /* Items count: prefer scan.completed, then enrichment total, then walk count. */
          state.itemsAdded ?? state.enrichTotal ?? state.filesFound ?? state.trickplayQueued ?? 0,
          state.itemsEnriched ?? state.enrichDone ?? 0,
          /* During trickplay: show actual done count. When finished: show final total. */
          trickplayActive ? (state.trickplayDone ?? 0) : (state.trickplayTotal ?? state.trickplayQueued ?? 0),
          state.trickplayTotal ?? state.trickplayQueued ?? 0,
        )}
      </p>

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
              <Tooltip
                content={
                  enrichFailedPaths && enrichFailedPaths.length > 0 ? (
                    <ul className="list-disc pl-4">
                      {enrichFailedPaths.map((p) => (
                        <li key={p} className="text-xs">
                          {p.split("/").pop() ?? p}
                        </li>
                      ))}
                    </ul>
                  ) : (
                    strings.setup.enrichFailuresSummary(enrichFailures)
                  )
                }
              >
                <span className="underline decoration-dotted underline-offset-2">
                  {strings.setup.enrichFailuresSummary(enrichFailures)}
                </span>
              </Tooltip>
              <span className="text-xs text-on-surface-variant/60">
                {strings.setup.enrichFailuresHint}
              </span>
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

      {ready ? (
        <>
          {!complete && (
            <p className="text-sm text-on-surface-variant">
              {trickplayActive
                ? strings.setup.trickplayContinues
                : strings.setup.enrichmentContinues}
            </p>
          )}
          <Button variant="accent" className="w-full" onClick={onContinue}>
            {strings.setup.continue}
          </Button>
        </>
      ) : (
        <Button variant="ghost" className="w-full" onClick={onCancel} disabled={cancelling}>
          {cancelling ? strings.setup.cancellingScan : strings.setup.cancelScan}
        </Button>
      )}
    </div>
  );
}
