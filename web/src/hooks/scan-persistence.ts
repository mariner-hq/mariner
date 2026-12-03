/**
 * localStorage persistence for scan progress, so the wizard survives a refresh
 * mid-scan; pure and separately testable from the scan hook.
 */

import { isScanProgressState, type ScanProgressState } from "@/hooks/scan-state";

const LS_KEY_PREFIX = "mariner:scan:";

/** @internal — exported for tests. */
export function loadScanProgress(libraryId: string): ScanProgressState | undefined {
  try {
    const raw = localStorage.getItem(LS_KEY_PREFIX + libraryId);
    if (raw) {
      const parsed: unknown = JSON.parse(raw);
      if (isScanProgressState(parsed)) return parsed;
    }
  } catch { /* corrupted — treat as missing */ }
  return undefined;
}

export function saveScanProgress(libraryId: string, state: ScanProgressState): void {
  try {
    localStorage.setItem(LS_KEY_PREFIX + libraryId, JSON.stringify(state));
  } catch { /* quota exceeded — silently drop */ }
}
