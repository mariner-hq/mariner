import { AlertCircle, Check, HelpCircle, Loader2 } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Progress } from "@/components/ui/Progress";
import { Tooltip } from "@/components/ui/Tooltip";
import {
  type AggregateScanProgress,
  phasesElapsed,
} from "@/hooks/scan-state";
import { strings } from "@/lib/strings";
import type { UseWizardScanResult } from "@/pages/setup/use-wizard-scan";

export function ScanStep({
  state,
  startFailures,
  cancelling,
  cancelError,
  onCancel,
  onContinue,
}: {
  state: AggregateScanProgress;
  startFailures: UseWizardScanResult["startFailures"];
  cancelling: boolean;
  cancelError?: string | null;
  onCancel: () => void;
  onContinue: () => void;
}) {
  const { phase } = state;
  const walking = phase === "walk";
  const finishing = phase === "finishing";
  const cancelled = state.cancelled === true;
  const terminal = phase === "complete";
  // Only an authoritative complete state renders completion labels/checkmarks;
  // finishing (background pools active) stays in progress, while cancelled is
  // terminal without being complete.
  const complete = terminal && !cancelled;
  const inProgress = !terminal;

  const enrichDone = state.enrichDone ?? 0;
  const enrichTotal = state.enrichTotal ?? 0;
  const enrichFailed = state.enrichFailed ?? 0;
  const enrichEpisodesWritten = state.enrichEpisodesWritten;
  const enrichFailedPaths = state.enrichmentFailedPaths ?? [];
  const probeDone = state.probeDone ?? 0;
  const probeTotal = state.probeTotal ?? 0;
  // Only show a timing once a phase has actually begun (elapsed > 0).
  const { enrichElapsed, probeElapsed } = phasesElapsed(state);

  const percent = complete ? 100 : 0;
  const indeterminate = inProgress && (phase === "idle" || walking || finishing);

  const itemsFound = state.itemsAdded ?? state.filesFound ?? 0;

  const heading = complete
    ? strings.setup.scanComplete
    : cancelled
      ? strings.setup.scanCancelled
      : strings.setup.scanning;
  const phaseLine = complete
    ? strings.setup.phaseCompleteCount(itemsFound)
    : cancelled
      ? strings.setup.phaseCancelled
      : finishing
        ? strings.setup.phaseFinishing
        : walking
          ? strings.setup.phaseFinding(state.filesFound ?? 0)
          : strings.setup.phasePreparing;
  const showPoolSummary = finishing || complete;

  const issues = state.issues ?? 0;
  const startFailureCount = startFailures.length;

  return (
    <div className="mt-8 space-y-4">
      {cancelError && <p role="alert" className="text-error">{cancelError}</p>}
      <h1 className="text-headline-md font-headline-md text-on-surface">
        {heading}
      </h1>

      <div className="flex items-baseline justify-between gap-2">
        {/* Persistent live region: phase transitions announce, while per-tick
            walk counts stay silent. */}
        <p
          role="status"
          aria-live={walking ? "off" : "polite"}
          className="flex items-center gap-2 text-sm text-on-surface-variant"
        >
          {inProgress && <Loader2 className="h-4 w-4 animate-spin text-accent-sea-glass" aria-hidden="true" />}
          {phaseLine}
        </p>
        {!indeterminate && <p className="text-numeral-data text-accent-sea-glass">{percent}%</p>}
      </div>
      <Progress value={percent} indeterminate={indeterminate} className="h-2" />

      {showPoolSummary && (
        <div className="space-y-1 rounded-lg border border-outline-variant/30 bg-surface-container px-4 py-3 text-xs text-on-surface-variant">
          {enrichTotal > 0 && (
            <p className="flex items-center gap-1.5">
              {complete ? (
                <Check className="h-3 w-3 text-accent-sea-glass" aria-hidden="true" />
              ) : (
                <Loader2 className="h-3 w-3 animate-spin text-accent-sea-glass" aria-hidden="true" />
              )}
              {complete
                ? strings.scan.bgMetadataComplete(enrichDone, enrichTotal, enrichFailed, enrichElapsed)
                : strings.scan.bgMetadata(enrichDone, enrichTotal, enrichFailed, enrichElapsed)}
            </p>
          )}
          {/* Show-first (TV) episodes-written line, shown whenever any library
              reported episodes — a mixed movie+TV scan shows both this and the
              item line above (gating on isShowFirstRun alone would hide it when
              movies are present). Only the terminal complete state flips the
              spinner to a check. */}
          {enrichEpisodesWritten !== undefined && enrichEpisodesWritten > 0 && (
            <p className="flex items-center gap-1.5">
              {complete ? (
                <Check className="h-3 w-3 text-accent-sea-glass" aria-hidden="true" />
              ) : (
                <Loader2 className="h-3 w-3 animate-spin text-accent-sea-glass" aria-hidden="true" />
              )}
              {complete
                ? strings.scan.bgEpisodesComplete(enrichEpisodesWritten, enrichElapsed)
                : strings.scan.bgEpisodes(enrichEpisodesWritten, enrichElapsed)}
            </p>
          )}
          {probeTotal > 0 && (
            <p className="flex items-center gap-1.5">
              {complete ? (
                <Check className="h-3 w-3 text-accent-sea-glass" aria-hidden="true" />
              ) : (
                <Loader2 className="h-3 w-3 animate-spin text-accent-sea-glass" aria-hidden="true" />
              )}
              {complete
                ? strings.scan.bgProbeComplete(probeDone, probeTotal, probeElapsed)
                : strings.scan.bgProbe(probeDone, probeTotal, probeElapsed)}
            </p>
          )}
        </div>
      )}

      {(issues > 0 || startFailureCount > 0 || enrichFailed > 0) && (
        <ul className="space-y-1.5 rounded-lg border border-outline-variant/30 bg-surface-container px-4 py-3 text-sm text-on-surface-variant">
          {issues > 0 && (
            <li className="flex items-center gap-2">
              <AlertCircle className="h-4 w-4 shrink-0 text-error" aria-hidden="true" />
              {strings.setup.issuesSummary(issues)}
            </li>
          )}
          {enrichFailed > 0 && (
            <li className="flex items-center gap-2">
              <AlertCircle className="h-4 w-4 shrink-0 text-error" aria-hidden="true" />
              {enrichFailedPaths.length > 0 ? (
                <Tooltip
                  content={
                    <ul className="max-h-40 overflow-y-auto space-y-0.5">
                      {enrichFailedPaths.map((p) => (
                        <li key={p} className="whitespace-nowrap">
                          {p.split("/").pop()?.split("\\").pop() ?? p}
                        </li>
                      ))}
                    </ul>
                  }
                  side="top"
                >
                  <span className="cursor-help underline decoration-dotted underline-offset-2">
                    {strings.setup.enrichFailuresSummary(enrichFailed)}
                  </span>
                </Tooltip>
              ) : (
                strings.setup.enrichFailuresSummary(enrichFailed)
              )}
            </li>
          )}
          {startFailures.map(({ id, name, message }) => (
            <li key={id} className="flex items-center gap-2">
              <AlertCircle className="h-4 w-4 shrink-0 text-error" aria-hidden="true" />
              <strong>{name}</strong>
              {strings.setup.scanStartFailed(message)}
            </li>
          ))}
        </ul>
      )}

      {terminal ? (
        <div className="flex items-center gap-2">
          <Button variant="accent" className="flex-1" onClick={onContinue}>
            {strings.setup.continue}
          </Button>
          {complete && (
            <Tooltip content={strings.scan.backgroundTooltip} side="top">
              <button
                type="button"
                aria-label={strings.common.moreInfo}
                className="shrink-0 cursor-help text-on-surface-variant transition-colors hover:text-on-surface"
              >
                <HelpCircle className="h-4 w-4" aria-hidden="true" />
              </button>
            </Tooltip>
          )}
        </div>
      ) : (
        <Button variant="ghost" className="w-full" onClick={onCancel} disabled={cancelling}>
          {cancelling ? strings.setup.cancellingScan : strings.setup.cancelScan}
        </Button>
      )}
    </div>
  );
}
