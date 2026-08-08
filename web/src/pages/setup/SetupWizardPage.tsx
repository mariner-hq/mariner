import { useEffect, useRef, useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { Button } from "@/components/ui/button";
import { MarinerLogo } from "@/components/mariner-logo/logo";
import { WavePattern } from "@/components/wave-pattern";
import { useCurrentUser } from "@/hooks/use-auth";
import { useCreateLibrary, useDetectedFolders } from "@/hooks/use-libraries";
import {
  INITIAL_SCAN_STATE,
  aggregateScanProgress,
  useCancelScan,
  useScansProgress,
  useStartScan,
  type ScanProgressState,
} from "@/hooks/use-scan";
import { isApiError } from "@/lib/api";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import type { components } from "@/types/api";
import {
  asLibraryType,
  type FolderCreateState,
  type FolderDraft,
  type LibraryType,
} from "./library-types";
import { FoldersStep } from "./components/folders-step";
import { ProfilesStep } from "./components/profiles-step";
import { ScanStep } from "./scan-step";

const TOTAL_STEPS = 4;

type LibraryResponse = components["schemas"]["LibraryResponse"];

/** Directory name of a path (wizard library names mirror the backend
 *  heuristic: name = the folder's basename). */
function basename(path: string): string {
  const trimmed = path.replace(/\/+$/, "");
  const last = trimmed.split("/").pop();
  return last && last.length > 0 ? last : trimmed;
}

/**
 * First-run setup wizard — welcome → folders → scan → profiles (15, MAR-101).
 * Coordinates hooks and mutations; delegates each step's UI to a dedicated
 * component under `./components/` (ADR-033/034).
 */
export function SetupWizardPage() {
  const navigate = useNavigate();
  const { data: currentUser, isLoading: sessionLoading } = useCurrentUser();
  const [step, setStep] = useState(1);
  const { data: detectedFolders = [] } = useDetectedFolders();
  const [folders, setFolders] = useState<FolderDraft[]>([]);
  const [states, setStates] = useState<Partial<Record<string, FolderCreateState>>>({});
  const [creating, setCreating] = useState(false);
  const [scanIds, setScanIds] = useState<string[]>([]);
  const [scanStartErrors, setScanStartErrors] = useState<Partial<Record<string, string>>>({});
  const [cancelling, setCancelling] = useState(false);
  // Track which library IDs have already been handed to startScan.mutate — a
  // ref avoids closure staleness when proceedToScan is called after state
  // updates that React hasn't committed yet.
  const startedScanIds = useRef<Set<string>>(new Set());
  const createLibrary = useCreateLibrary();
  const startScan = useStartScan();
  const cancelScan = useCancelScan();

  // Non-admin gate: the wizard only ever runs on a fresh server where the
  // first user is admin. A session belonging to a standard user goes home;
  // no session (loading/error) renders — the register→wizard hop depends on it.
  useEffect(() => {
    if (!sessionLoading && currentUser && !currentUser.is_admin) {
      void navigate({ to: "/" });
    }
  }, [sessionLoading, currentUser, navigate]);

  // Seed the working list from the real detect-folders probe once it lands
  // (detected folders are pre-added, type suggestion editable — P15.2).
  useEffect(() => {
    if (detectedFolders.length === 0) return;
    setFolders((current) =>
      current.length > 0
        ? current
        : detectedFolders.map((detected) => ({
            path: detected.path,
            type: asLibraryType(detected.type),
            sizeBytes: detected.size_bytes,
            itemCount: detected.item_count,
          })),
    );
  }, [detectedFolders]);

  // One SSE subscription for all scanned libraries; a library whose scan
  // could not start counts as finished so the step can't hang on it.
  const byId = useScansProgress(scanIds);

  // Everything below this gate is presentation — all hooks ran above.
  // Non-admins open a brief SSE subscription from useScansProgress before
  // the useEffect redirect fires; it closes cleanly on unmount.
  if (currentUser && !currentUser.is_admin) return null;

  const statesForScan: ScanProgressState[] = scanIds.map((id) => {
    if (scanStartErrors[id] !== undefined) return { ...INITIAL_SCAN_STATE, phase: "complete" };
    return byId[id] ?? INITIAL_SCAN_STATE;
  });
  const scanState = aggregateScanProgress(statesForScan);
  const startFailureMessages = scanIds
    .map((id) => scanStartErrors[id])
    .filter((message): message is string => message !== undefined);

  // ---- Folder-list callbacks (called by FoldersStep) ----
  function addFolder(path: string, type: LibraryType) {
    setFolders((current) =>
      current.some((draft) => draft.path === path) ? current : [...current, { path, type }],
    );
  }

  function changeType(path: string, type: LibraryType) {
    setFolders((current) => current.map((draft) => (draft.path === path ? { ...draft, type } : draft)));
  }

  function removeFolder(path: string) {
    setFolders((current) => current.filter((draft) => draft.path !== path));
  }

  /** Create a library per not-yet-created folder, then advance to the scan
   *  step — but only when every folder row resolved. Failed rows stay visible
   *  with their server message inline; retry skips the already-created ones. */
  async function handleContinue() {
    const pending = folders.filter((draft) => states[draft.path]?.status !== "created");
    if (pending.length === 0) {
      proceedToScan(scanIds);
      return;
    }
    setCreating(true);
    setStates((current) => {
      const next = { ...current };
      pending.forEach((draft) => {
        next[draft.path] = { status: "creating" };
      });
      return next;
    });
    const results = await Promise.all(
      pending.map(
        async (
          draft,
        ): Promise<
          | { path: string; ok: true; library: LibraryResponse }
          | { path: string; ok: false; message: string }
        > => {
          try {
            const library = await createLibrary.mutateAsync({
              name: basename(draft.path),
              path: draft.path,
              type: draft.type,
            });
            return { path: draft.path, ok: true, library };
          } catch (error) {
            return { path: draft.path, ok: false, message: isApiError(error) ? error.message : strings.common.unknownError };
          }
        },
      ),
    );
    const nextStates: Partial<Record<string, FolderCreateState>> = { ...states };
    results.forEach((result) => {
      nextStates[result.path] = result.ok
        ? { status: "created", libraryId: result.library.id }
        : { status: "error", message: result.message };
    });
    setStates(nextStates);
    setCreating(false);
    const createdIds = results.filter((result) => result.ok).map((result) => result.library.id);
    if (folders.every((draft) => nextStates[draft.path]?.status === "created")) {
      proceedToScan([...scanIds, ...createdIds]);
    }
  }

  /** Move to the scan step and start a pipeline for each not-yet-started
   *  library. A failed start is recorded so the wizard can't hang — the
   *  message surfaces in the failure summary. */
  function proceedToScan(ids: string[]) {
    setScanIds(ids);
    setStep(3);
    ids.forEach((id) => {
      if (startedScanIds.current.has(id)) return;
      startedScanIds.current.add(id);
      startScan.mutate(id, {
        onError: (error) => {
          setScanStartErrors((current) => ({
            ...current,
            [id]: isApiError(error) ? error.message : strings.common.unknownError,
          }));
        },
      });
    });
  }

  function handleCancelScans() {
    setCancelling(true);
    scanIds.forEach((id) => cancelScan.mutate(id));
  }

  return (
    <div className="maritime-gradient vignette relative flex min-h-screen flex-col items-center justify-center overflow-hidden p-gutter-mobile">
      <div className="pointer-events-none absolute inset-0 opacity-5">
        <WavePattern fill className="h-full w-full text-on-surface" />
      </div>

      <div className="relative z-10 w-full max-w-lg rounded-xl border border-outline-variant/30 bg-surface-container-high p-8 shadow-2xl">
        <div className="flex items-center justify-between">
          <span className="flex items-center gap-2 text-headline-md font-headline-md text-accent-sea-glass">
            <MarinerLogo size={28} aria-hidden="true" />
            {strings.setup.brand}
          </span>
          <span className="text-label-md text-on-surface-variant">{strings.setup.step(step, TOTAL_STEPS)}</span>
        </div>

        <div className="mt-4 flex gap-1.5">
          {Array.from({ length: TOTAL_STEPS }, (_, index) => (
            <span
              key={index}
              className={cn("h-1 flex-1 rounded-full", index < step ? "bg-accent-sea-glass" : "bg-surface-container-highest")}
            />
          ))}
        </div>

        {step === 1 && (
          <div className="mt-10 text-center">
            <h1 className="text-headline-lg font-headline-lg text-on-surface">{strings.setup.getStarted}</h1>
            <p className="mx-auto mt-3 max-w-sm text-body-md text-on-surface-variant">{strings.setup.welcomeBody}</p>
            <Button variant="accent" className="mt-8" onClick={() => setStep(2)}>
              {strings.setup.getStarted}
            </Button>
          </div>
        )}

        {step === 2 && (
          <FoldersStep
            folders={folders}
            states={states}
            creating={creating}
            onAdd={addFolder}
            onRemove={removeFolder}
            onTypeChange={changeType}
            onContinue={() => void handleContinue()}
          />
        )}

        {step === 3 && (
          <ScanStep
            state={scanState}
            startFailures={startFailureMessages}
            cancelling={cancelling}
            onCancel={handleCancelScans}
            onContinue={() => setStep(4)}
          />
        )}

        {step === 4 && <ProfilesStep onFinish={() => { /* setup-complete hook reserved for MAR-091 */ }} />}
      </div>
    </div>
  );
}
