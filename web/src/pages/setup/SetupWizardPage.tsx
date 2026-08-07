import { useEffect, useState } from "react";
import { Check, FolderPlus, Plus, User } from "lucide-react";
import { Avatar } from "@/components/ui/avatar";
import { Button } from "@/components/ui/button";
import { MarinerLogo } from "@/components/mariner-logo/logo";
import { WavePattern } from "@/components/wave-pattern";
import { useDetectedFolders } from "@/hooks/use-libraries";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import { FIELD_INPUT_CLASSES as inputClasses } from "@/lib/constants";
import { DetectedFoldersList } from "./detected-folders-list";
import { ScanStep } from "./scan-step";

const TOTAL_STEPS = 4;

/** First-run setup wizard — welcome → folders → scan → profiles (15). */
export function SetupWizardPage() {
  const [step, setStep] = useState(1);
  const [folder, setFolder] = useState("");
  const { data: detectedFolders = [] } = useDetectedFolders();
  // Editable-draft copy of the (mock) detected folders: local add/remove edits
  // live here until the API swap routes them through the cache (ADR-038).
  const [folders, setFolders] = useState(detectedFolders);
  const [scanPercent, setScanPercent] = useState(0);
  const [scanning, setScanning] = useState(false);
  const [done, setDone] = useState(false);

  // Simulated scan ticker — effect-owned so it stops if the wizard unmounts.
  useEffect(() => {
    if (!scanning) return;
    const interval = window.setInterval(() => {
      setScanPercent((value) => Math.min(100, value + 5));
    }, 300);
    return () => window.clearInterval(interval);
  }, [scanning]);

  useEffect(() => {
    if (scanPercent >= 100) setScanning(false);
  }, [scanPercent]);

  function startScan() {
    setStep(3);
    setScanPercent(0);
    setScanning(true);
  }

  function addFolder() {
    if (!folder.trim()) return;
    setFolders((current) => [...current, { path: folder.trim(), type: "movie", sizeBytes: 0, itemCount: 0 }]);
    setFolder("");
  }

  return (
    <div className="maritime-gradient vignette relative flex min-h-screen flex-col items-center justify-center overflow-hidden p-gutter-mobile">
      <div className="pointer-events-none absolute inset-0 opacity-5">
        <WavePattern fill className="h-full w-full text-on-surface" />
      </div>

      {done ? (
        <div className="relative z-10 w-full max-w-md rounded-xl border border-outline-variant/30 bg-surface-container-high p-8 text-center shadow-2xl">
          <div className="mx-auto flex h-14 w-14 items-center justify-center rounded-full bg-accent-sea-glass/15 text-accent-sea-glass">
            <Check className="h-7 w-7" aria-hidden="true" />
          </div>
          <h1 className="mt-4 text-headline-md font-headline-md text-on-surface">{strings.setup.done}</h1>
          <p className="mt-2 text-body-md text-on-surface-variant">{strings.setup.doneBody}</p>
        </div>
      ) : (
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
            <div className="mt-8 space-y-5">
              <h1 className="text-headline-md font-headline-md text-on-surface">{strings.setup.addFolders}</h1>
              <div className="flex gap-2">
                <input
                  value={folder}
                  onChange={(event) => setFolder(event.target.value)}
                  placeholder={strings.setup.folderPlaceholder}
                  aria-label={strings.setup.folderPath}
                  className={inputClasses}
                />
                <Button variant="accent" className="gap-2" onClick={addFolder} disabled={!folder.trim()}>
                  <FolderPlus className="h-4 w-4" aria-hidden="true" />
                  {strings.setup.addFolder}
                </Button>
              </div>
              <DetectedFoldersList folders={folders} />
              <Button variant="accent" className="w-full" onClick={startScan}>
                {strings.setup.continue}
              </Button>
            </div>
          )}

          {step === 3 && <ScanStep percent={scanPercent} onContinue={() => setStep(4)} />}

          {step === 4 && (
            <div className="mt-8 space-y-5">
              <h1 className="text-headline-md font-headline-md text-on-surface">{strings.setup.whoWatches}</h1>
              <div className="flex items-center gap-3 rounded-lg border border-accent-sea-glass/40 bg-accent-sea-glass/10 px-4 py-3">
                <Avatar name={strings.setup.adminProfile} size="lg" />
                <div className="flex-1">
                  <p className="font-medium text-on-surface">{strings.setup.adminProfile}</p>
                  <p className="text-xs text-on-surface-variant">{strings.shell.atUsername("admin")}</p>
                </div>
                <Check className="h-4 w-4 text-accent-sea-glass" aria-hidden="true" />
              </div>
              <div className="flex gap-3">
                {/* Profile creation + invite-by-link land with the users API —
                    disabled (not dead buttons) until the swap wires them. */}
                <button type="button" disabled className="flex flex-1 cursor-not-allowed items-center justify-center gap-2 rounded-lg border border-dashed border-outline-variant px-4 py-3 text-sm text-on-surface-variant/60 disabled:opacity-60">
                  <Plus className="h-4 w-4" aria-hidden="true" />
                  {strings.setup.addProfile}
                </button>
                <button type="button" disabled className="flex flex-1 cursor-not-allowed items-center justify-center gap-2 rounded-lg border border-dashed border-outline-variant px-4 py-3 text-sm text-on-surface-variant/60 disabled:opacity-60">
                  <User className="h-4 w-4" aria-hidden="true" />
                  {strings.setup.inviteByLink}
                </button>
              </div>
              <Button variant="accent" className="w-full" onClick={() => setDone(true)}>
                {strings.setup.finish}
              </Button>
            </div>
          )}
        </div>
      )}
    </div>
  );
}
