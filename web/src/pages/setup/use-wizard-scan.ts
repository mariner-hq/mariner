import { useCallback, useRef, useState } from "react";
import { useCancelScan, useScansProgress, useStartScan } from "@/hooks/use-scan";
import {
  INITIAL_SCAN_STATE,
  aggregateScanProgress,
  type AggregateScanProgress,
  type ScanProgressState,
} from "@/hooks/scan-state";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

type LibraryResponse = components["schemas"]["LibraryResponse"];

export interface UseWizardScanResult {
  scanState: AggregateScanProgress;
  startFailureMessages: string[];
  cancelling: boolean;
  /** Record the ids and start a pipeline for each not-yet-started library
   *  (merges with any already-tracked ids). */
  addScans: (ids: string[]) => void;
  /** Cancel only libraries that are still scanning. Returns false when
   *  nothing was left to cancel — the caller advances the wizard. */
  cancelScans: () => boolean;
}

/** Wizard step-3 scan orchestration: kicks off a pipeline per library,
 *  aggregates the SSE tickers, and cancels cooperatively. A library whose
 *  scan could not start counts as finished so the step can't hang on it. */
export function useWizardScan(libraries: LibraryResponse[]): UseWizardScanResult {
  const startScan = useStartScan();
  const cancelScan = useCancelScan();
  const [scanIds, setScanIds] = useState<string[]>([]);
  const [scanStartErrors, setScanStartErrors] = useState<Partial<Record<string, string>>>({});
  const [cancelling, setCancelling] = useState(false);
  // Track which library IDs have already been handed to startScan.mutate — a
  // ref avoids closure staleness when addScans is called after state updates
  // that React hasn't committed yet.
  const startedScanIds = useRef<Set<string>>(new Set());

  // One SSE subscription for all scanned libraries.
  const byId = useScansProgress(scanIds);

  const statesForScan: ScanProgressState[] = scanIds.map((id) => {
    if (scanStartErrors[id] !== undefined) return { ...INITIAL_SCAN_STATE, phase: "complete" };
    return byId[id] ?? INITIAL_SCAN_STATE;
  });
  const scanState = aggregateScanProgress(statesForScan);
  const startFailureMessages = scanIds
    .map((id) => scanStartErrors[id])
    .filter((message): message is string => message !== undefined);

  const addScans = useCallback(
    (ids: string[]) => {
      setScanIds((current) => Array.from(new Set([...current, ...ids])));
      for (const id of ids) {
        if (startedScanIds.current.has(id)) continue;
        startedScanIds.current.add(id);
        startScan.mutate(id, {
          onError: (error) => {
            setScanStartErrors((currentErrors) => ({
              ...currentErrors,
              [id]: isApiError(error) ? error.message : strings.common.unknownError,
            }));
          },
        });
      }
    },
    [startScan],
  );

  const cancelScans = useCallback((): boolean => {
    const stillScanning = scanIds.filter((id) => {
      const lib = libraries.find((l) => l.id === id);
      const progress = byId[id];
      // A library is still scanning if its persisted status is "scanning"
      // OR the live progress state hasn't reached "complete".
      if (lib?.scan_status === "scanning") return true;
      if (progress && progress.phase !== "complete" && progress.phase !== "idle") return true;
      return false;
    });
    if (stillScanning.length === 0) return false;
    setCancelling(true);
    stillScanning.forEach((id) => cancelScan.mutate(id));
    return true;
  }, [scanIds, libraries, byId, cancelScan]);

  return { scanState, startFailureMessages, cancelling, addScans, cancelScans };
}
