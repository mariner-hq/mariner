import { ErrorState } from "@/components/ui/error-state";
import { ErrorBrand } from "@/components/errors/error-layout";
import { strings } from "@/lib/strings";

// Pattern bodies carry the full plain-language sentence; there is no separate
// title/action copy per pattern, so ErrorState renders the sentence as its title.
const PATTERNS = [
  strings.errorPages.patterns.streaming,
  strings.errorPages.patterns.metadata,
  strings.errorPages.patterns.limits,
];

/** Showcase of plain-language error patterns (16). */
export function ErrorPatternsPage() {
  return (
    <div className="relative flex min-h-screen flex-col overflow-hidden">
      <div className="maritime-gradient vignette absolute inset-0" />
      <header className="relative z-10 p-gutter-desktop">
        <ErrorBrand />
      </header>
      <main className="relative z-10 mx-auto w-full max-w-lg flex-1 px-6 py-8">
        <h1 className="text-headline-lg font-headline-lg text-on-surface">{strings.errorPages.patterns.title}</h1>
        <div className="mt-6 space-y-3">
          {PATTERNS.map((body) => (
            <ErrorState key={body} title={body} />
          ))}
        </div>
      </main>
    </div>
  );
}
