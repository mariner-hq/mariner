import { useEffect, useRef, useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { Button } from "@/components/ui/Button";
import { MarinerMark } from "@/components/mariner-logo/MarinerMark";
import { WavePattern } from "@/components/WavePattern";
import { useCurrentUser } from "@/hooks/use-auth";
import { useDetectedFolders, useLibraries } from "@/hooks/use-libraries";
import { useSetupStatus, useCompleteSetup } from "@/hooks/use-setup";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import { FoldersStep } from "./components/FoldersStep";
import { ProvidersStep } from "./components/ProvidersStep";
import { useWizardFolders } from "./use-wizard-folders";
import { useWizardProviders } from "./use-wizard-providers";
import { useWizardScan } from "./use-wizard-scan";
import { ScanStep } from "./ScanStep";

const TOTAL_STEPS = 4;

/**
 * First-run setup wizard: welcome → providers → folders → scan, then home.
 * Provider state lives in `use-wizard-providers`; folder and scan state live in
 * `use-wizard-folders` / `use-wizard-scan`; each step's UI is a component under `./components/`.
 */
export function SetupWizardPage() {
  const navigate = useNavigate();
  const { data: currentUser, isLoading: sessionLoading } = useCurrentUser();
  useEffect(() => {
    if (!sessionLoading && !currentUser?.is_admin) {
      void navigate({ to: currentUser ? "/" : "/login" });
    }
  }, [sessionLoading, currentUser, navigate]);

  return currentUser?.is_admin ? <AdminSetup /> : null;
}

function AdminSetup() {
  const navigate = useNavigate();
  const setup = useSetupStatus();
  const [step, setStep] = useState(1);
  const { mutate, isIdle, isPending, isError, isSuccess } = useCompleteSetup();
  const autoStarted = useRef(false);
  const entering = step === 1 && isIdle;
  const completed = entering && setup.data?.setup_completed === true;
  const configured = step === 1 && setup.isSuccess && !setup.data.setup_completed && setup.data.has_libraries;

  useEffect(() => {
    if (isSuccess) void navigate({ to: "/" });
    else if (completed) void navigate({ to: "/admin/libraries" });
    else if (configured && !setup.isFetching && !autoStarted.current) {
      autoStarted.current = true;
      mutate();
    }
  }, [completed, configured, mutate, navigate, setup.isFetching, isSuccess]);

  if (isSuccess || completed) return null;
  if (entering && (setup.isError || setup.isPaused)) {
    return (
      <div role="alert" className="p-6 text-center">
        <p>{strings.setup.statusError}</p>
        <Button onClick={() => void setup.refetch()}>{strings.error.retry}</Button>
      </div>
    );
  }
  if (entering && (!setup.isSuccess || setup.isFetching)) {
    return <p role="status">{strings.auth.loading}</p>;
  }

  return (
    <>
      {isError && (
        <div role="alert" className="p-4 text-center text-error">
          <p>{strings.setup.completionError}</p>
          <Button onClick={() => mutate()}>{strings.error.retry}</Button>
        </div>
      )}
      {configured ? (isPending && <p role="status">{strings.auth.loading}</p>) : (
        <WizardSteps step={step} setStep={setStep}
          saving={isPending} completeSetup={() => mutate()} />
      )}
    </>
  );
}

interface WizardStepsProps {
  step: number;
  setStep: (step: number) => void;
  saving: boolean;
  completeSetup: () => void;
}

function WizardSteps({ step, setStep, saving, completeSetup }: WizardStepsProps) {
  const { data: libraries = [] } = useLibraries();
  const { data: detectedFolders = [] } = useDetectedFolders();
  const {
    folders,
    states,
    creating,
    addFolder,
    changeType,
    changeLanguage,
    removeFolder,
    createPendingLibraries,
  } = useWizardFolders(detectedFolders);
  const {
    tmdbKey,
    tvdbKey,
    setTmdbKey,
    setTvdbKey,
    validation,
    testKey,
    saving: providersSaving,
    keyErrors,
    providerKeys,
    settingsLoading,
    settingsError,
    retrySettings,
    tvmazeEnabled,
    tvmazeSaving,
    tvmazeError,
    changeTvmaze,
    saveKeys,
  } = useWizardProviders();
  const { scanState, startFailures, cancelling, cancelError, addScans, cancelScans } = useWizardScan(libraries);

  /** Save entered provider keys (validated server-side), then advance only when every save succeeded. */
  async function handleProvidersContinue() {
    if (await saveKeys()) setStep(3);
  }

  /** Create a library per folder, then advance to the scan step only when every row resolved; failed rows stay visible with their server message. */
  async function handleContinue() {
    const created = await createPendingLibraries();
    if (!created) return;
    setStep(4);
    addScans(created);
  }

  /** Cancel only libraries that are still scanning; nothing-left-to-cancel means the run is over, so go home. */
  function handleCancelScans() {
    if (!cancelScans()) completeSetup();
  }

  /** On the providers step, skip advances to folders; everywhere else it exits the wizard. */
  function handleSkip() {
    if (step === 2) {
      if (providersSaving || tvmazeSaving) return;
      setStep(3);
      return;
    }
    completeSetup();
  }

  return (
    <div inert={saving} aria-busy={saving} className="maritime-gradient vignette relative flex min-h-screen flex-col items-center justify-center overflow-hidden p-gutter-mobile">
      <div className="pointer-events-none absolute inset-0 opacity-5">
        <WavePattern fill className="h-full w-full text-on-surface" />
      </div>

      <div className="welcome-canvas relative z-10 w-full max-w-2xl rounded-2xl border chrome-border p-5 sm:p-8 shadow-2xl md:p-12">
        <div className="flex items-center justify-between">
          <span className="flex items-center gap-2 text-headline-md font-headline-md text-accent-sea-glass">
            <MarinerMark size={28} aria-hidden="true" />
            {strings.setup.brand}
          </span>
          <span aria-live="polite" className="text-label-md text-on-surface-variant">{strings.setup.step(step, TOTAL_STEPS)}</span>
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
            <MarinerMark className="mx-auto size-32 sm:size-50" aria-hidden="true" />
            <h1 className="browse-title mt-6 text-on-surface">{strings.setup.getStarted}</h1>
            <p className="mx-auto mt-3 max-w-sm text-body-md text-on-surface-variant">{strings.setup.welcomeBody}</p>
            <Button variant="accent" className="mt-8" onClick={() => setStep(2)}>
              {strings.setup.getStarted}
            </Button>
          </div>
        )}

        {step === 2 && (
          <ProvidersStep
            tmdbKey={tmdbKey}
            tvdbKey={tvdbKey}
            onTmdbKeyChange={setTmdbKey}
            onTvdbKeyChange={setTvdbKey}
            tmdbState={validation.tmdb}
            tvdbState={validation.tvdb}
            onTestTmdb={() => void testKey("tmdb")}
            onTestTvdb={() => void testKey("tvdb")}
            keyErrors={keyErrors}
            tmdbKeyInfo={providerKeys.tmdb}
            tvdbKeyInfo={providerKeys.tvdb}
            settingsLoading={settingsLoading}
            settingsError={settingsError}
            onRetrySettings={retrySettings}
            tvmazeEnabled={tvmazeEnabled}
            tvmazeSaving={tvmazeSaving}
            tvmazeError={tvmazeError}
            onTvmazeChange={(enabled) => void changeTvmaze(enabled)}
            saving={providersSaving || tvmazeSaving}
            onContinue={() => void handleProvidersContinue()}
          />
        )}

        {step === 3 && (
          <FoldersStep
            folders={folders}
            states={states}
            creating={creating}
            onAdd={addFolder}
            onRemove={removeFolder}
            onTypeChange={changeType}
            onLanguageChange={changeLanguage}
            onContinue={() => void handleContinue()}
          />
        )}

        {step === 4 && (
          <ScanStep
            state={scanState}
            startFailures={startFailures}
            cancelling={cancelling}
            cancelError={cancelError}
            onCancel={handleCancelScans}
            onContinue={completeSetup}
          />
        )}

        <button
          type="button"
          onClick={handleSkip}
          disabled={creating || (step === 2 && (providersSaving || tvmazeSaving))}
          className="mt-6 w-full text-center text-label-md text-on-surface-variant transition-colors hover:text-on-surface-variant disabled:opacity-50"
        >
          {step === 2 ? strings.setup.skipStep : strings.setup.skipSetup}
        </button>
        {step < 4 && step !== 2 && (
          <p className="mt-1 text-center text-body-sm text-on-surface-variant">{strings.setup.skipHint}</p>
        )}
      </div>
    </div>
  );
}
