import { Check, Loader2 } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";
import type { components } from "@/types/api";

type ThemeSummary = components["schemas"]["ThemeSummaryResponse"];

/** A compact radio-card picker. Clicking a card is the explicit commit — there
 *  is no separate "apply" step, and no auto-save while exploring options. */
export function ThemePicker({
  themes,
  selected,
  loading,
  error,
  applying,
  onSelect,
  onRetry,
}: {
  themes: ThemeSummary[];
  /** Theme id, or "" for the system default. */
  selected: string;
  loading: boolean;
  error: boolean;
  applying: boolean;
  onSelect: (themeId: string) => void;
  onRetry: () => void;
}) {
  if (loading) {
    return (
      <p className="text-sm text-on-surface-variant" role="status">
        {strings.profile.appearance.loading}
      </p>
    );
  }

  if (error) {
    return (
      <div className="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-error/30 bg-error/5 px-3.5 py-2.5">
        <p className="text-sm text-error">{strings.profile.appearance.loadError}</p>
        <Button size="sm" variant="outline" onClick={onRetry}>
          {strings.error.retry}
        </Button>
      </div>
    );
  }

  const options = [
    { id: "", name: strings.profile.appearance.systemDefault },
    ...themes.map((theme) => ({ id: theme.id, name: theme.name })),
  ];

  return (
    <div
      role="radiogroup"
      aria-label={strings.profile.appearance.theme}
      className="grid gap-2 sm:grid-cols-2"
    >
      {options.map((option) => {
        const active = selected === option.id;
        return (
          <button
            key={option.id || "system"}
            type="button"
            role="radio"
            aria-checked={active}
            disabled={applying}
            onClick={() => {
              if (!active) onSelect(option.id);
            }}
            className={cn(
              "flex min-h-12 items-center justify-between gap-3 rounded-lg border px-4 py-3 text-left transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring",
              active
                ? "border-accent-sea-glass bg-accent-sea-glass/10"
                : "border-outline-variant/40 hover:border-outline-variant hover:bg-surface-container-high",
              applying && "opacity-60",
            )}
          >
            <span className="truncate text-sm font-medium text-on-surface">{option.name}</span>
            {active && applying ? (
              <Loader2 className="h-4 w-4 shrink-0 animate-spin text-accent-sea-glass" aria-hidden="true" />
            ) : active ? (
              <Check className="h-4 w-4 shrink-0 text-accent-sea-glass" aria-hidden="true" />
            ) : null}
          </button>
        );
      })}
    </div>
  );
}
