import { useState } from "react";
import { useParams } from "@tanstack/react-router";
import { ArrowLeft, Play } from "lucide-react";
import { PosterCard } from "@/components/media/PosterCard";
import { EmptyState } from "@/components/ui/EmptyState";
import { Button } from "@/components/ui/Button";
import { MarinerLogo } from "@/components/mariner-logo/MarinerLogo";
import { WavePattern } from "@/components/WavePattern";
import { useGuestLibraryItems } from "@/hooks/use-guest";
import { strings } from "@/lib/strings";

const DEMO_TOKEN = "demo";

/** Public token-scoped guest landing → browse (13, MAR-036). No session. */
export function GuestSharePage() {
  const { token } = useParams({ from: "/share/$token" });
  const [entered, setEntered] = useState(false);
  const { data: items = [] } = useGuestLibraryItems();

  if (token !== DEMO_TOKEN) {
    return (
      <div className="maritime-gradient vignette relative flex min-h-screen flex-col items-center justify-center overflow-hidden p-6 text-center">
        <WavePattern className="h-16 w-32 text-accent-sea-glass" />
        <EmptyState title={strings.guest.expired} body={strings.guest.revoked} className="py-8 min-h-0" />
      </div>
    );
  }

  if (!entered) {
    return (
      <div className="maritime-gradient vignette relative flex min-h-screen flex-col overflow-hidden">
        <div className="pointer-events-none absolute inset-0 opacity-5">
          <WavePattern fill className="h-full w-full text-on-surface" />
        </div>
        <div className="z-10 flex flex-1 flex-col items-center justify-center gap-6 p-6 text-center">
          <div className="flex h-16 w-16 items-center justify-center rounded-full border border-outline-variant/50 bg-primary-container text-accent-sea-glass">
            <MarinerLogo size={40} aria-hidden="true" />
          </div>
          <div>
            <h1 className="text-headline-lg font-headline-lg text-on-surface">{strings.guest.landingTitle}</h1>
            <p className="mx-auto mt-2 max-w-sm text-body-md text-on-surface-variant">{strings.guest.landingBody}</p>
          </div>
          <Button variant="accent" className="gap-2" onClick={() => setEntered(true)}>
            <Play className="h-4 w-4 fill-current" aria-hidden="true" />
            {strings.guest.browse}
          </Button>
        </div>
        <footer className="relative z-10 flex items-center justify-between gap-4 px-gutter-desktop py-6">
          <p className="text-label-md text-on-surface-variant">{strings.brand.footer}</p>
          <nav className="flex gap-4">
            {[strings.brand.footerDocs, strings.brand.footerPrivacy, strings.brand.footerSupport].map((item) => (
              <span key={item} className="text-label-md text-on-surface-variant">
                {item}
              </span>
            ))}
          </nav>
        </footer>
      </div>
    );
  }

  return (
    <div className="min-h-screen bg-background">
      <header className="flex h-16 items-center justify-between border-b border-outline-variant bg-surface px-gutter-desktop">
        <button
          type="button"
          aria-label={strings.common.back}
          onClick={() => setEntered(false)}
          className="rounded-full p-2 text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface"
        >
          <ArrowLeft className="h-5 w-5" />
        </button>
        <span className="flex items-center gap-2 text-headline-md font-headline-md text-accent-sea-glass">
          <MarinerLogo size={28} aria-hidden="true" />
          {strings.brand.name}
        </span>
        <span className="w-9" aria-hidden="true" />
      </header>
      <main className="content-main px-gutter-mobile py-8 md:px-gutter-desktop">
        <h1 className="text-headline-lg font-headline-lg text-on-surface">{strings.guest.browseTitle}</h1>
        <p className="mt-1 text-body-md text-on-surface-variant">{strings.guest.landingBody}</p>
        <div className="mt-6 grid grid-cols-2 gap-x-4 gap-y-8 sm:grid-cols-3 md:grid-cols-4 xl:grid-cols-5">
          {items.map((item) => (
            <PosterCard key={item.id} item={item} />
          ))}
        </div>
      </main>
    </div>
  );
}
