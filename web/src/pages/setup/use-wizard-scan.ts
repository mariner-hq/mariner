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

export interface UseWizardScanResult {
  scanState: AggregateScanProgress;
  startFailureMessages: string[];
  cancelling: boolean;
  /** Record the ids and start a pipeline for each not-yet-started library. */
  addScans: (ids: string[]) => void;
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
  const [scanStartErrors, setScanStartErrors] = useState<Partial<Record<string, string>>>({});
  const [cancelling, setCancelling] = useState(false);
  // A ref avoids closure staleness when addScans runs after uncommitted state updates.
  const startedScanIds = useRef<Set<string>>(new Set());

  const byId = useScansProgress(scanIds);

  const statesForScan: ScanProgressState[] = scanIds.map((id) => {
    if (scanStartErrors[id] !== undefined) return { ...INITIAL_SCAN_STATE, phase: "complete" };
    const ticker = byId[id] ?? INITIAL_SCAN_STATE;
    const library = libraries.find((candidate) => candidate.id === id);
    // Combine live/persisted ticker state with the persisted library snapshot
    // so completion survives refreshes and missed terminal events.
    return library ? resolveScanProgress(ticker, library) : ticker;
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
              [id]: isApiError(error) ? apiErrorMessage(error) : strings.common.unknownError,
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
      // Still scanning if the persisted status says so or live progress hasn't completed.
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
