import { useCallback, useRef, useState } from "react";
import { useCancelScan, useScansProgress, useStartScan } from "@/hooks/use-scan";
import {
  INITIAL_SCAN_STATE,
  aggregateScanProgress,
  resolveScanProgress,
  type AggregateScanProgress,
  type ScanProgressState,
} from "@/hooks/scan-state";
import { apiErrorMessage, isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type LibraryResponse = components["schemas"]["LibraryResponse"];
type ScanFailure = { id: string; name: string; message: string };

export interface UseWizardScanResult {
  scanState: AggregateScanProgress;
  startFailures: ScanFailure[];
  cancelling: boolean;
  cancelError: string | null;
  /** Record the ids and start a pipeline for each not-yet-started library. */
  addScans: (created: Pick<LibraryResponse, "id" | "name">[]) => void;
  /** Cancel only libraries still scanning; false when nothing was left, so the caller advances. */
  cancelScans: () => boolean;
}

/** Wizard step-3 scan orchestration: a pipeline per library, an SSE aggregate and a
 *  cooperative cancel. A library whose scan cannot start counts as finished so the
 *  step can't hang on it. */
export function useWizardScan(libraries: LibraryResponse[]): UseWizardScanResult {
  const startScan = useStartScan();
  const cancelScan = useCancelScan();
  const [scanIds, setScanIds] = useState<string[]>([]);
  const [scanStartErrors, setScanStartErrors] = useState<Record<string, ScanFailure>>({});
  const [cancelling, setCancelling] = useState(false);
  const [cancelError, setCancelError] = useState<string | null>(null);
  // A ref avoids closure staleness when addScans runs after uncommitted state updates.
  const startedScanIds = useRef<Set<string>>(new Set());

  const byId = useScansProgress(scanIds);

  const statesForScan: ScanProgressState[] = scanIds.map((id) => {
    if (Object.hasOwn(scanStartErrors, id)) return { ...INITIAL_SCAN_STATE, phase: "complete" };
    const ticker = byId[id] ?? INITIAL_SCAN_STATE;
    const library = libraries.find((candidate) => candidate.id === id);
    // Combine live/persisted ticker state with the persisted library snapshot
    // so completion survives refreshes and missed terminal events.
    return library ? resolveScanProgress(ticker, library) : ticker;
  });
  const scanState = aggregateScanProgress(statesForScan);
  const startFailures = Object.values(scanStartErrors);

  const addScans = useCallback(
    (created: Pick<LibraryResponse, "id" | "name">[]) => {
      setScanIds((current) => Array.from(new Set([...current, ...created.map(({ id }) => id)])));
      for (const { id, name } of created) {
        if (startedScanIds.current.has(id)) continue;
        startedScanIds.current.add(id);
        // Per-call mutate callbacks only observe the last concurrent request.
        void startScan.mutateAsync(id).catch((error: unknown) => {
          setScanStartErrors((currentErrors) => ({
            ...currentErrors,
            [id]: { id, name, message: isApiError(error) ? apiErrorMessage(error) : strings.common.unknownError },
          }));
        });
      }
    },
    [startScan],
  );

  const cancelScans = useCallback((): boolean => {
    const stillScanning = scanIds.filter((id) => {
      const lib = libraries.find((l) => l.id === id);
      const progress = byId[id];
      // Still scanning if the persisted status says so or live progress hasn't completed.
      if (lib?.scan_status === "scanning") return true;
      if (progress && progress.phase !== "complete" && progress.phase !== "idle") return true;
      return false;
    });
    if (stillScanning.length === 0) return false;
    setCancelling(true);
    setCancelError(null);
    void Promise.allSettled(stillScanning.map((id) => cancelScan.mutateAsync(id))).then((results) => {
      if (results.some((result) => result.status === "rejected")) {
        setCancelError(strings.error.generic);
        setCancelling(false);
      }
    });
    return true;
  }, [scanIds, libraries, byId, cancelScan]);

  return { scanState, startFailures, cancelling, cancelError, addScans, cancelScans };
}
