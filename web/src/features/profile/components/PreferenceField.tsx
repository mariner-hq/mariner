import { Select } from "@/components/ui/Select";
import { Slider } from "@/components/ui/Slider";
import { Switch } from "@/components/ui/Switch";
import {
  controlForKind,
  LANGUAGE_OPTIONS,
  oneOfOptions,
  preferenceLabel,
  type Preference,
} from "@/features/profile/lib/preference-model";

export interface PreferenceFieldProps {
  preference: Preference;
  onChange: (key: string, value: unknown) => void;
  disabled?: boolean;
}

function asBoolean(value: unknown): boolean {
  return typeof value === "boolean" ? value : false;
}

function asNumber(value: unknown): number {
  return typeof value === "number" ? value : Number(value) || 0;
}

function asString(value: unknown): string {
  return typeof value === "string" ? value : String(value ?? "");
}

/** Renders the control a preference's kind calls for. Unknown kinds fall back
 *  to a read-only value so a new backend preference is never silently lost. */
export function PreferenceField({ preference, onChange, disabled }: PreferenceFieldProps) {
  const label = preferenceLabel(preference.key);

  switch (controlForKind(preference.kind)) {
    case "switch":
      return (
        <Switch
          checked={asBoolean(preference.value)}
          onCheckedChange={(checked) => onChange(preference.key, checked)}
          label={label}
          disabled={disabled}
        />
      );
    case "slider": {
      const value = asNumber(preference.value);
      return (
        <div className="flex items-center gap-3">
          <Slider
            value={value}
            onValueChange={(next) => onChange(preference.key, next)}
            label={label}
            disabled={disabled}
            className="max-w-xs"
          />
          <span className="w-10 text-right text-sm tabular-nums text-on-surface-variant">{value}%</span>
        </div>
      );
    }
    case "language":
      return (
        <Select
          aria-label={label}
          value={asString(preference.value)}
          onChange={(event) => onChange(preference.key, event.target.value)}
          options={LANGUAGE_OPTIONS}
          disabled={disabled}
          className="min-w-48"
        />
      );
    case "select": {
      const value = asString(preference.value);
      const options = oneOfOptions(preference.key);
      // Unknown oneof key: keep the current value selectable rather than
      // dropping it from a control with no options.
      const effective = options.length > 0 ? options : [{ value, label: value }];
      return (
        <Select
          aria-label={label}
          value={value}
          onChange={(event) => onChange(preference.key, event.target.value)}
          options={effective}
          disabled={disabled}
          className="min-w-48"
        />
      );
    }
  }
}
