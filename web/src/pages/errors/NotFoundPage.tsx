import { Compass } from "lucide-react";
import { BackHomeLink, ErrorBrand, ErrorLayout } from "@/components/errors/error-layout";
import { strings } from "@/lib/strings";

/** 404 — "This page drifted offshore" (16). */
export function NotFoundPage() {
  return (
    <div className="relative flex min-h-screen flex-col overflow-hidden">
      <div className="maritime-gradient vignette absolute inset-0" />
      <header className="relative z-10 p-gutter-desktop">
        <ErrorBrand />
      </header>
      <main className="relative z-10 flex flex-1 flex-col justify-center">
        <ErrorLayout
          icon={<Compass className="h-10 w-10" aria-hidden="true" />}
          title={strings.errorPages.notFoundTitle}
          body={strings.errorPages.notFoundBody}
        >
          <BackHomeLink />
        </ErrorLayout>
      </main>
    </div>
  );
}
