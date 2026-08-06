import { WifiOff } from "lucide-react";
import { ErrorBrand, ErrorLayout } from "@/components/errors/error-layout";
import { strings } from "@/lib/strings";

/** Full-page offline state (16 connection lost). */
export function OfflinePage() {
  return (
    <div className="relative flex min-h-screen flex-col overflow-hidden">
      <div className="maritime-gradient vignette absolute inset-0" />
      <header className="relative z-10 p-gutter-desktop">
        <ErrorBrand />
      </header>
      <main className="relative z-10 flex flex-1 flex-col justify-center">
        <ErrorLayout
          icon={<WifiOff className="h-10 w-10" aria-hidden="true" />}
          title={strings.errorPages.offlineTitle}
          body={strings.errorPages.offlineBody}
        />
      </main>
    </div>
  );
}
