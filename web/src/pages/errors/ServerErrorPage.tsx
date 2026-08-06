import { TriangleAlert } from "lucide-react";
import { BackHomeLink, ErrorBrand, ErrorLayout } from "@/components/errors/error-layout";
import { strings } from "@/lib/strings";

/** 500 — server error (16); also the route errorComponent. */
export function ServerErrorPage() {
  return (
    <div className="relative flex min-h-screen flex-col overflow-hidden">
      <div className="maritime-gradient vignette absolute inset-0" />
      <header className="relative z-10 p-gutter-desktop">
        <ErrorBrand />
      </header>
      <main className="relative z-10 flex flex-1 flex-col justify-center">
        <ErrorLayout
          icon={<TriangleAlert className="h-10 w-10" aria-hidden="true" />}
          title={strings.errorPages.serverTitle}
          body={strings.errorPages.serverBody}
        >
          <BackHomeLink />
        </ErrorLayout>
      </main>
    </div>
  );
}
