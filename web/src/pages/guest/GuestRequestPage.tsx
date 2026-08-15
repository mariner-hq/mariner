import { useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { Barcode, Plus, X } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { MarinerLogo } from "@/components/mariner-logo/MarinerLogo";
import { WavePattern } from "@/components/WavePattern";
import { useGuestRequestItem } from "@/hooks/use-guest";
import { strings } from "@/lib/strings";

/** Mobile guest flow — add a title by barcode (13). */
export function GuestRequestPage() {
  const navigate = useNavigate();
  const [scanned, setScanned] = useState(false);
  const { data: requestItem } = useGuestRequestItem();

  return (
    <div className="maritime-gradient vignette relative flex min-h-screen flex-col overflow-hidden">
      <div className="pointer-events-none absolute inset-0 opacity-5">
        <WavePattern fill className="h-full w-full text-on-surface" />
      </div>
      <header className="relative z-10 flex items-center justify-between px-gutter-mobile py-4">
        <span className="flex items-center gap-2 text-headline-md font-headline-md text-accent-sea-glass">
          <MarinerLogo size={28} aria-hidden="true" />
          {strings.brand.name}
        </span>
        <button
          type="button"
          aria-label={strings.common.close}
          onClick={() => void navigate({ to: "/login" })}
          className="rounded-full p-2 text-on-surface-variant transition-colors hover:text-on-surface"
        >
          <X className="h-5 w-5" />
        </button>
      </header>

      <main className="relative z-10 flex flex-1 flex-col items-center justify-center gap-6 p-6 text-center">
        {scanned ? (
          <>
            <div className="w-full max-w-sm rounded-xl border border-outline-variant/30 bg-surface-container-high p-6 shadow-2xl">
              <p className="text-label-md uppercase tracking-wider text-accent-sea-glass">{requestItem.meta}</p>
              <h1 className="mt-2 text-headline-md font-headline-md text-on-surface">{requestItem.title}</h1>
              <Button variant="accent" className="mt-5 w-full gap-2" onClick={() => setScanned(false)}>
                <Plus className="h-4 w-4" aria-hidden="true" />
                {strings.guest.add}
              </Button>
            </div>
          </>
        ) : (
          <>
            <div className="flex h-24 w-24 items-center justify-center rounded-full border border-outline-variant/50 bg-primary-container text-accent-sea-glass">
              <Barcode className="h-12 w-12" aria-hidden="true" />
            </div>
            <div>
              <h1 className="text-headline-lg font-headline-lg text-on-surface">{strings.guest.barcodeTitle}</h1>
              <p className="mx-auto mt-2 max-w-sm text-body-md text-on-surface-variant">{strings.guest.requestBody}</p>
            </div>
            <Button variant="accent" onClick={() => setScanned(true)}>
              {strings.guest.requestTitleField}
            </Button>
          </>
        )}
      </main>
    </div>
  );
}
