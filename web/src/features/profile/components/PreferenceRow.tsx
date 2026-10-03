import { strings } from "@/lib/strings";
import {
  preferenceHint,
  preferenceLabel,
  sourceLabel,
  type Preference,
} from "@/features/profile/lib/preference-model";
import { PreferenceField } from "@/features/profile/components/PreferenceField";

export interface PreferenceRowProps {
  preference: Preference;
  onChange: (key: string, value: unknown) => void;
  onReset: (key: string) => void;
  disabled?: boolean;
  /** Save/reset failure for this row (surfaced under the controls). */
  error?: string | null;
}

/** One preference: label, hint, source, control, and reset. */
export function PreferenceRow({ preference, onChange, onReset, disabled, error }: PreferenceRowProps) {
  const label = preferenceLabel(preference.key);
  const hint = preferenceHint(preference.key);
  return (
    <div className="flex flex-wrap items-center justify-between gap-3 border-b border-outline-variant/30 py-3 last:border-b-0">
      <div className="min-w-0">
        <p className="text-sm font-medium text-on-surface">{label}</p>
        {hint && <p className="text-xs text-on-surface-variant">{hint}</p>}
        <p className="mt-0.5 text-xs text-on-surface-variant/80">{sourceLabel(preference.source)}</p>
        {error && (
          <p role="alert" className="mt-0.5 text-xs text-error">
            {error}
          </p>
        )}
      </div>
      <div className="flex items-center gap-2">
        <PreferenceField preference={preference} onChange={onChange} disabled={disabled} />
        <button
          type="button"
          onClick={() => onReset(preference.key)}
          disabled={disabled}
          className="rounded-md px-2 py-1 text-xs text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface disabled:opacity-50"
        >
          {strings.profile.preferences.reset}
        </button>
      </div>
    </div>
  );
}
