/**
 * localStorage persistence for scan progress — the wizard seeds from it on
 * mount and survives a refresh mid-scan. Split from `use-scan.ts` so the
 * persistence logic is a pure, testable module.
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
