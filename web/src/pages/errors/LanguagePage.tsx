import { useState } from "react";
import { Check, Languages } from "lucide-react";
import { ErrorBrand, ErrorLayout } from "@/components/errors/error-layout";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

/** Interface-language showcase — i18n-ready strings module is the swap point (16). */
export function LanguagePage() {
  const [language, setLanguage] = useState("English");

  return (
    <div className="relative flex min-h-screen flex-col overflow-hidden">
      <div className="maritime-gradient vignette absolute inset-0" />
      <header className="relative z-10 p-gutter-desktop">
        <ErrorBrand />
      </header>
      <main className="relative z-10 flex flex-1 flex-col justify-center">
        <ErrorLayout
          icon={<Languages className="h-10 w-10" aria-hidden="true" />}
          title={strings.errorPages.language}
          body={strings.errorPages.patterns.title}
        >
          <div className="mt-2 w-full max-w-xs space-y-1.5 text-left">
            {strings.errorPages.languages.map((option) => {
              const active = option === language;
              return (
                <button
                  key={option}
                  type="button"
                  onClick={() => setLanguage(option)}
                  className={cn(
                    "flex w-full items-center justify-between rounded-lg border px-4 py-2.5 text-sm transition-colors",
                    active
                      ? "border-accent-sea-glass bg-accent-sea-glass/15 text-accent-sea-glass"
                      : "border-outline-variant/50 text-on-surface hover:border-outline-variant",
                  )}
                >
                  {option}
                  {active && <Check className="h-4 w-4" aria-hidden="true" />}
                </button>
              );
            })}
          </div>
        </ErrorLayout>
      </main>
    </div>
  );
}
