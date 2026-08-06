import { Lock } from "lucide-react";
import { BackHomeLink, ErrorBrand, ErrorLayout } from "@/components/errors/error-layout";
import { strings } from "@/lib/strings";

/** 403 — no access (16). */
export function ForbiddenPage() {
  return (
    <div className="relative flex min-h-screen flex-col overflow-hidden">
      <div className="maritime-gradient vignette absolute inset-0" />
      <header className="relative z-10 p-gutter-desktop">
        <ErrorBrand />
      </header>
      <main className="relative z-10 flex flex-1 flex-col justify-center">
        <ErrorLayout
          icon={<Lock className="h-10 w-10" aria-hidden="true" />}
          title={strings.errorPages.forbiddenTitle}
          body={strings.errorPages.forbiddenBody}
        >
          <p className="text-body-md text-on-surface-variant">{strings.errorPages.askOwner}</p>
          <BackHomeLink />
        </ErrorLayout>
      </main>
    </div>
  );
}
