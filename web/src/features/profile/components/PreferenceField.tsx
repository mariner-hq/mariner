import { useEffect, useRef, useState } from "react";
import { Select } from "@/components/ui/Select";
import { Slider } from "@/components/ui/Slider";
import { Switch } from "@/components/ui/Switch";
import { strings } from "@/lib/strings";
import {
  controlForKind,
  INTERFACE_LANGUAGE_KEY,
  INTERFACE_LANGUAGE_OPTIONS,
  LANGUAGE_OPTIONS,
  oneOfOptions,
  preferenceLabel,
  preferenceSuffix,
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

const SLIDER_DEBOUNCE_MS = 400;

/** Range slider that reports changes only after the user stops dragging (and on
 *  unmount), so a drag writes one preference; bounds come from the registry. */
function DebouncedSlider({
  value,
  label,
  disabled,
  min,
  max,
  suffix,
  onCommit,
}: {
  value: number;
  label: string;
  disabled?: boolean;
  min: number;
  max: number;
  suffix: string;
  onCommit: (value: number) => void;
}) {
  const [local, setLocal] = useState(value);
  // The row is keyed by its value, so a change remounts this control and re-seeds
  // `local` — no prop→state sync effect.

  const commitRef = useRef(onCommit);
  commitRef.current = onCommit;
  const timerRef = useRef<number | null>(null);
  const pendingRef = useRef<number | null>(null);

  // Flush a pending value if the row unmounts mid-drag (navigation).
  useEffect(
    () => () => {
      if (timerRef.current !== null) window.clearTimeout(timerRef.current);
      if (pendingRef.current !== null) commitRef.current(pendingRef.current);
    },
    [],
  );

  function handle(next: number) {
    setLocal(next);
    pendingRef.current = next;
    if (timerRef.current !== null) window.clearTimeout(timerRef.current);
    timerRef.current = window.setTimeout(() => {
      timerRef.current = null;
      if (pendingRef.current !== null) {
        commitRef.current(pendingRef.current);
        pendingRef.current = null;
      }
    }, SLIDER_DEBOUNCE_MS);
  }

  return (
    <div className="flex items-center gap-3">
      <Slider
        value={local}
        onValueChange={handle}
        label={label}
        disabled={disabled}
        min={min}
        max={max}
        className="max-w-xs"
      />
      <span className="w-10 text-end text-sm tabular-nums text-on-surface-variant">
        {local}
        {suffix}
      </span>
    </div>
  );
}

/** Interface language is draft-until-Apply: arrow-key stepping through a native
 *  select must not persist intermediate values or reload the page mid-choice. */
function InterfaceLanguageSelect({
  label,
  value,
  options,
  disabled,
  onCommit,
}: {
  label: string;
  value: string;
  options: Parameters<typeof Select>[0]["options"];
  disabled?: boolean;
  onCommit: (value: string) => void;
}) {
  const [draft, setDraft] = useState(value);
  const dirty = draft !== value;
  return (
    <div className="flex items-center gap-2">
      <Select
        aria-label={label}
        value={draft}
        onChange={(event) => setDraft(event.target.value)}
        options={options}
        disabled={disabled}
        className="min-w-48"
      />
      <button
        type="button"
        onClick={() => onCommit(draft)}
        disabled={disabled || !dirty}
        className="rounded-md bg-primary px-2.5 py-1 text-xs font-medium text-primary-foreground transition-colors hover:bg-primary/90 disabled:opacity-40"
      >
        {strings.profile.preferences.apply}
      </button>
    </div>
  );
}

/** Renders the control a preference's kind calls for; an unknown kind falls back to
 *  a read-only value so a new backend preference is never silently lost. */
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
        <DebouncedSlider
          value={value}
          label={label}
          disabled={disabled}
          min={0}
          max={100}
          suffix="%"
          onCommit={(next) => onChange(preference.key, next)}
        />
      );
    }
    case "range": {
      const value = asNumber(preference.value);
      return (
        <DebouncedSlider
          value={value}
          label={label}
          disabled={disabled}
          min={preference.min ?? 0}
          max={preference.max ?? 100}
          suffix={preferenceSuffix(preference.key)}
          onCommit={(next) => onChange(preference.key, next)}
        />
      );
    }
    case "language": {
      const options =
        preference.key === INTERFACE_LANGUAGE_KEY ? INTERFACE_LANGUAGE_OPTIONS : LANGUAGE_OPTIONS;
      if (preference.key === INTERFACE_LANGUAGE_KEY) {
        return (
          <InterfaceLanguageSelect
            label={label}
            value={asString(preference.value)}
            options={options}
            disabled={disabled}
            onCommit={(next) => onChange(preference.key, next)}
          />
        );
      }
      return (
        <Select
          aria-label={label}
          value={asString(preference.value)}
          onChange={(event) => onChange(preference.key, event.target.value)}
          options={options}
          disabled={disabled}
          className="min-w-48"
        />
      );
    }
    case "select": {
      const value = asString(preference.value);
      // The registry ships the allowed tokens; an unknown key falls back to its
      // current value so it still renders something selectable.
      const options = oneOfOptions(preference.options);
      const effective = options.length > 0 ? options : value ? [{ value, label: value }] : [];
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
