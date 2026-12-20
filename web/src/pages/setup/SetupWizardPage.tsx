import { useEffect, useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { Button } from "@/components/ui/Button";
import { MarinerMark } from "@/components/mariner-logo/MarinerMark";
import { WavePattern } from "@/components/WavePattern";
import { useCurrentUser } from "@/hooks/use-auth";
import { useDetectedFolders, useLibraries } from "@/hooks/use-libraries";
import { usePreferences, useSetPreference } from "@/features/profile/hooks/use-preferences";
import { SETUP_COMPLETION_KEY } from "@/lib/onboarding";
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
  const [step, setStep] = useState(1);
  const { data: detectedFolders = [] } = useDetectedFolders();
  const { data: libraries = [], isLoading: librariesLoading } = useLibraries();
  const preferences = usePreferences();
  const setPreference = useSetPreference();
  const setupCompleted =
    preferences.data?.find((preference) => preference.key === SETUP_COMPLETION_KEY)?.value === true;
  const preferencesPending = currentUser?.is_admin === true && preferences.isLoading;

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
  const { scanState, startFailureMessages, cancelling, addScans, cancelScans } = useWizardScan(libraries);

  // The wizard is the zero-libraries on-ramp: a standard user goes home, and an admin
  // whose libraries exist or whose first setup already completed never enters it again.
  // The `step === 1` guard keeps the gate entry-only, since the wizard creates libraries
  // mid-flow and writes the completion marker while advancing.
  useEffect(() => {
    if (sessionLoading || librariesLoading) return;
    if (currentUser && !currentUser.is_admin) {
      void navigate({ to: "/" });
    } else if (preferencesPending) {
      return;
    } else if (step === 1 && setupCompleted) {
      void navigate({ to: "/admin/libraries" });
    } else if (libraries.length > 0 && step === 1) {
      void navigate({ to: "/" });
    }
  }, [
    sessionLoading,
    librariesLoading,
    currentUser,
    preferencesPending,
    libraries,
    step,
    setupCompleted,
    navigate,
  ]);

  // Hold null while queries resolve so the wizard chrome can't flash before the redirect.
  if (sessionLoading || librariesLoading || preferencesPending) return null;

  // Mirrors the redirect effect: non-admin, completed setup, or first run already done.
  if (currentUser && !currentUser.is_admin) return null;
  if (step === 1 && (setupCompleted || libraries.length > 0)) return null;

  async function completeSetup(destination: "/" | "/admin/libraries" = "/") {
    try {
      await setPreference.mutateAsync({ key: SETUP_COMPLETION_KEY, value: true });
    } catch {
      // Leave the wizard even if the marker write failed; revisiting /setup is
      // still guarded by the library check and no in-app CTA links there.
    }
    void navigate({ to: destination });
  }

  /** Save entered provider keys (validated server-side), then advance only when every save succeeded. */
  async function handleProvidersContinue() {
    if (await saveKeys()) setStep(3);
  }

  /** Create a library per folder, then advance to the scan step only when every row resolved; failed rows stay visible with their server message. */
  async function handleContinue() {
    const { createdIds, allCreated } = await createPendingLibraries();
    if (!allCreated) return;
    setStep(4);
    addScans(createdIds);
  }

  /** Cancel only libraries that are still scanning; nothing-left-to-cancel means the run is over, so go home. */
  function handleCancelScans() {
    if (!cancelScans()) void completeSetup("/");
  }

  /** On the providers step, skip advances to folders; everywhere else it exits the wizard. */
  function handleSkip() {
    if (step === 2) {
      if (providersSaving || tvmazeSaving) return;
      setStep(3);
      return;
    }
    void completeSetup("/");
  }

  return (
    <div className="maritime-gradient vignette relative flex min-h-screen flex-col items-center justify-center overflow-hidden p-gutter-mobile">
      <div className="pointer-events-none absolute inset-0 opacity-5">
        <WavePattern fill className="h-full w-full text-on-surface" />
      </div>

      <div className="welcome-canvas relative z-10 w-full max-w-2xl rounded-2xl border chrome-border p-8 shadow-2xl md:p-12">
        <div className="flex items-center justify-between">
          <span className="flex items-center gap-2 text-headline-md font-headline-md text-accent-sea-glass">
            <MarinerMark size={28} aria-hidden="true" />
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
            <MarinerMark className="mx-auto h-50 w-50" aria-hidden="true" />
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
            startFailures={startFailureMessages}
            cancelling={cancelling}
            onCancel={handleCancelScans}
            onContinue={() => void completeSetup("/")}
          />
        )}

        <button
          type="button"
          onClick={handleSkip}
          disabled={step === 2 && (providersSaving || tvmazeSaving)}
          className="mt-6 w-full text-center text-label-md text-on-surface-variant/60 transition-colors hover:text-on-surface-variant disabled:opacity-50"
        >
          {strings.setup.skipForNow}
        </button>
      </div>
    </div>
  );
}
