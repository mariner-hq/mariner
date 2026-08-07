import { Link } from "@tanstack/react-router";
import { ArrowLeft, Code, Coffee, Globe } from "lucide-react";
import { WavePattern } from "@/components/wave-pattern";
import { strings } from "@/lib/strings";

const PROVIDERS = [
  { name: strings.support.github, icon: Code, note: strings.support.codeMonthly },
  { name: strings.support.openCollective, icon: Globe, note: strings.support.openCollectiveMonthly },
  { name: strings.support.kofi, icon: Coffee, note: strings.support.kofiOneOff },
] as const;

/** Donation / support page — community funded, never paywalled (15). */
export function DonatePage() {
  return (
    <div className="maritime-gradient vignette relative flex min-h-screen flex-col items-center justify-center overflow-hidden p-gutter-mobile">
      <div className="pointer-events-none absolute inset-0 opacity-5">
        <WavePattern fill className="h-full w-full text-on-surface" />
      </div>
      <div className="relative z-10 w-full max-w-md">
        <Link to="/login" className="mb-6 inline-flex items-center gap-2 text-sm text-on-surface-variant transition-colors hover:text-on-surface">
          <ArrowLeft className="h-4 w-4" aria-hidden="true" />
          {strings.support.returnHome}
        </Link>
        <div className="rounded-xl border border-outline-variant/30 bg-surface-container-high p-8 shadow-2xl">
          <h1 className="text-headline-lg font-headline-lg text-on-surface">{strings.support.title}</h1>
          <p className="mt-2 text-body-md text-on-surface-variant">{strings.support.body}</p>
          {/* Real donation links land with MAR-041 — never fabricate URLs.
              Until then the cards are informational, not dead buttons. */}
          <div className="mt-6 space-y-3">
            {PROVIDERS.map(({ name, icon: Icon, note }) => (
              <div
                key={name}
                className="flex w-full items-center gap-4 rounded-lg border border-outline-variant/40 bg-surface-container px-4 py-3.5 text-left"
              >
                <Icon className="h-6 w-6 text-accent-sea-glass" aria-hidden="true" />
                <span className="flex-1">
                  <span className="block font-medium text-on-surface">{name}</span>
                  <span className="block text-xs text-on-surface-variant">{note}</span>
                </span>
              </div>
            ))}
          </div>
        </div>
      </div>
    </div>
  );
}
