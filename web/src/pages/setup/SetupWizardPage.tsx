import { useEffect, useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { Button } from "@/components/ui/Button";
import { MarinerLogo } from "@/components/mariner-logo/MarinerLogo";
import { WavePattern } from "@/components/WavePattern";
import { useCurrentUser } from "@/hooks/use-auth";
import { useDetectedFolders, useLibraries } from "@/hooks/use-libraries";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import { FoldersStep } from "./components/FoldersStep";
import { useWizardFolders } from "./use-wizard-folders";
import { useWizardScan } from "./use-wizard-scan";
import { ScanStep } from "./ScanStep";

const TOTAL_STEPS = 3;

/**
 * First-run setup wizard — welcome → folders → scan (15, MAR-101). The scan
 * step is the finish line: once it completes, the wizard lands straight on
 * the home page. Coordinates hooks and mutations; delegates each step's UI to
 * a dedicated component under `./components/` and each step's state to a
 * dedicated hook (`use-wizard-folders` / `use-wizard-scan`) (ADR-033/034).
 */
export function SetupWizardPage() {
  const navigate = useNavigate();
  const { data: currentUser, isLoading: sessionLoading } = useCurrentUser();
  const [step, setStep] = useState(1);
  const { data: detectedFolders = [] } = useDetectedFolders();
  const { data: libraries = [], isLoading: librariesLoading } = useLibraries();

  const { folders, states, creating, addFolder, changeType, removeFolder, createPendingLibraries } =
    useWizardFolders(detectedFolders);
  const { scanState, startFailureMessages, cancelling, addScans, cancelScans } = useWizardScan(libraries);

  // First-run gate (P15.1): the wizard is the zero-libraries on-ramp. A
  // standard-user session goes home; an admin arriving with libraries already
  // configured is past first run — the admin "Add library" form is the ongoing
  // process. The `step === 1` guard keeps the gate entry-only: the wizard
  // itself creates libraries mid-flow without tripping it.
  useEffect(() => {
    if (sessionLoading || librariesLoading) return;
    if ((currentUser && !currentUser.is_admin) || (libraries.length > 0 && step === 1)) {
      void navigate({ to: "/" });
    }
  }, [sessionLoading, librariesLoading, currentUser, libraries, step, navigate]);

  // Loading state: hold null while queries resolve — prevents the wizard
  // chrome from flashing for a frame before the redirect kicks in.
  if (sessionLoading || librariesLoading) return null;

  // Everything below this gate is presentation — all hooks ran above. The
  // gate mirrors the redirect effect (non-admin, or first run already done).
  if ((currentUser && !currentUser.is_admin) || (libraries.length > 0 && step === 1)) return null;

  /** Create a library per not-yet-created folder, then advance to the scan
   *  step — but only when every folder row resolved. Failed rows stay visible
   *  with their server message inline; retry skips the already-created ones. */
  async function handleContinue() {
    const { createdIds, allCreated } = await createPendingLibraries();
    if (!allCreated) return;
    setStep(3);
    addScans(createdIds);
  }

  /** Cancel only libraries that are still scanning — completed scans
   *  are skipped (the hook reports nothing left to cancel). With the scan
   *  step the wizard's last, nothing-left-to-cancel means the run is over:
   *  go straight home. */
  function handleCancelScans() {
    if (!cancelScans()) void navigate({ to: "/" });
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
            <MarinerLogo className="mx-auto h-50 w-50" aria-hidden="true" />
            <h1 className="mt-6 text-headline-lg font-headline-lg text-on-surface">{strings.setup.getStarted}</h1>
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
            onContinue={() => void navigate({ to: "/" })}
          />
        )}

        {/* P15.1: the wizard is skippable to the app at any step. */}
        <button
          type="button"
          onClick={() => void navigate({ to: "/" })}
          className="mt-6 w-full text-center text-label-md text-on-surface-variant/60 transition-colors hover:text-on-surface-variant"
        >
          {strings.setup.skipForNow}
        </button>
      </div>
    </div>
  );
}
