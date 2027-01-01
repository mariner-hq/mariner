import { Link } from "@tanstack/react-router";
import { ArrowLeft } from "lucide-react";
import { SupportLinks } from "@/components/SupportLinks";
import { WavePattern } from "@/components/WavePattern";
import { strings } from "@/lib/strings";

/** Donation / support page — community funded, never paywalled. */
export function DonatePage() {
  return (
    <div className="maritime-gradient vignette relative flex min-h-screen flex-col items-center justify-center overflow-hidden p-gutter-mobile">
      <div className="pointer-events-none absolute inset-0 opacity-5">
        <WavePattern fill className="h-full w-full text-on-surface" />
      </div>
      <div className="relative z-10 w-full max-w-md">
        <Link to="/" className="mb-6 inline-flex items-center gap-2 text-sm text-on-surface-variant transition-colors hover:text-on-surface">
          <ArrowLeft className="h-4 w-4" aria-hidden="true" />
          {strings.support.returnHome}
        </Link>
        <div className="rounded-xl border border-outline-variant/30 bg-surface-container-high p-8 shadow-2xl">
          <h1 className="text-headline-lg font-headline-lg text-on-surface">{strings.support.title}</h1>
          <p className="mt-2 text-body-md text-on-surface-variant">{strings.support.body}</p>
          <SupportLinks />
        </div>
      </div>
    </div>
  );
}
