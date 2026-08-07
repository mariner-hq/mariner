import { useEffect, useState } from "react";
import { Check, Loader2, RefreshCw, Server } from "lucide-react";
import { AdminNav } from "@/components/admin/admin-nav";
import { FIELD_INPUT_CLASSES as adminInputClasses } from "@/lib/constants";
import { Button } from "@/components/ui/button";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

const STEPS = ["selectSource", "connection", "mapping"] as const;
type StepId = (typeof STEPS)[number];

const STEP_LABELS: Record<StepId, string> = {
  selectSource: strings.admin.import.selectSource,
  connection: strings.admin.import.connection,
  mapping: strings.admin.import.mapping,
};

/** Fields mirrored from the source server, rendered source → target. */
const MAPPED_FIELDS = [
  strings.admin.import.fieldTitle,
  strings.admin.import.fieldYear,
  strings.admin.import.fieldPoster,
  strings.admin.import.fieldOverview,
];

/** Import wizard — select source → connect → mapping (11 import wizard). */
export function AdminImportPage() {
  const [step, setStep] = useState<StepId>("selectSource");
  const [serverUrl, setServerUrl] = useState<string>(strings.admin.import.serverUrlPlaceholder);
  const [connecting, setConnecting] = useState(false);
  const [done, setDone] = useState(false);

  // Effect-owned connect timer — cleared on unmount.
  useEffect(() => {
    if (!connecting) return;
    const timeout = window.setTimeout(() => {
      setConnecting(false);
      setStep("mapping");
    }, 1_600);
    return () => window.clearTimeout(timeout);
  }, [connecting]);

  function finish() {
    setDone(true);
  }

  const stepIndex = STEPS.indexOf(step);

  return (
    <div className="mx-auto max-w-2xl py-4">
      <h1 className="text-headline-lg font-headline-lg text-on-surface">{strings.admin.import.title}</h1>
      <p className="mt-1 text-body-md text-on-surface-variant">{strings.admin.import.subtitle}</p>
      <AdminNav />

      <ol className="mt-6 flex items-center gap-2">
        {STEPS.map((id, index) => {
          const label = STEP_LABELS[id];
          const active = index === stepIndex;
          const complete = index < stepIndex;
          const stepContent = (
            <>
              <span
                className={cn(
                  "flex h-7 w-7 items-center justify-center rounded-full text-xs font-semibold",
                  complete ? "bg-accent-sea-glass text-on-primary" : active ? "bg-secondary-container text-on-secondary-container" : "bg-surface-container-high text-on-surface-variant",
                )}
              >
                {complete ? <Check className="h-4 w-4" aria-hidden="true" /> : index + 1}
              </span>
              <span className={cn("text-sm", active ? "text-on-surface" : "text-on-surface-variant")}>{label}</span>
            </>
          );
          return (
            <li key={id} className="flex items-center gap-2">
              {complete ? (
                <button type="button" onClick={() => setStep(id)} className="flex items-center gap-2" aria-current="step">
                  {stepContent}
                </button>
              ) : (
                <span className="flex items-center gap-2" aria-current={active ? "step" : undefined}>
                  {stepContent}
                </span>
              )}
              {index < STEPS.length - 1 && <span className="mx-1 h-px w-8 bg-outline-variant" aria-hidden="true" />}
            </li>
          );
        })}
      </ol>

      <section className="mt-6 rounded-xl border border-outline-variant/30 bg-surface-container p-6">
        {step === "selectSource" && (
          <>
            <button
              type="button"
              onClick={() => setStep("connection")}
              className="flex w-full items-center gap-4 rounded-lg border border-outline-variant/40 bg-surface-container-high p-4 text-left transition-colors hover:border-accent-sea-glass"
            >
              <Server className="h-8 w-8 text-accent-sea-glass" aria-hidden="true" />
              <span>
                <span className="block font-medium text-on-surface">{strings.admin.import.plex}</span>
                <span className="block text-sm text-on-surface-variant">{strings.admin.import.connectingVia}</span>
              </span>
            </button>
          </>
        )}

        {step === "connection" && (
          <div className="space-y-4">
            <label htmlFor="server-url" className="block text-label-md uppercase tracking-wider text-on-surface-variant">
              {strings.admin.import.serverUrl}
            </label>
            <input
              id="server-url"
              value={serverUrl}
              onChange={(event) => setServerUrl(event.target.value)}
              disabled={connecting}
              className={cn(adminInputClasses, "disabled:opacity-50")}
            />
            <Button variant="accent" className="w-full gap-2" onClick={() => setConnecting(true)} disabled={connecting || !serverUrl.trim()}>
              {connecting ? (
                <>
                  <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
                  {strings.admin.import.connecting}
                </>
              ) : (
                strings.admin.import.connect
              )}
            </Button>
          </div>
        )}

        {step === "mapping" && (
          <div className="space-y-4">
            <p className="flex items-center gap-2 text-sm text-on-surface-variant">
              <RefreshCw className="h-4 w-4 text-accent-sea-glass" aria-hidden="true" />
              {strings.admin.import.mapped}
            </p>
            <ul className="divide-y divide-outline-variant/20 rounded-lg border border-outline-variant/30">
              {MAPPED_FIELDS.map((field) => (
                <li key={field} className="flex items-center justify-between px-4 py-2.5 text-sm">
                  <span className="text-on-surface-variant">{field}</span>
                  <span className="flex items-center gap-2 text-on-surface">
                    <Check className="h-4 w-4 text-accent-sea-glass" aria-hidden="true" />
                    {strings.admin.import.mappingArrow}
                    {field}
                  </span>
                </li>
              ))}
            </ul>
            <Button variant="accent" className="w-full gap-2" onClick={finish} disabled={done}>
              {done ? (
                <>
                  <Check className="h-4 w-4" aria-hidden="true" />
                  {strings.admin.import.done}
                </>
              ) : (
                strings.admin.import.finish
              )}
            </Button>
          </div>
        )}
      </section>
    </div>
  );
}
