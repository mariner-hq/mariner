import { Badge } from "@/components/ui/Badge";
import { Input } from "@/components/ui/Input";
import { Select } from "@/components/ui/Select";
import { Switch } from "@/components/ui/Switch";
import { strings } from "@/lib/strings";
import { NUMERIC_KINDS, valueString } from "@/pages/admin/settings/setting-values";
import type { components } from "@/types/api";

type SettingValueResponse = components["schemas"]["SettingValueResponse"];

const LOG_LEVEL_OPTIONS = ["trace", "debug", "info", "warn", "error"] as const;

const LOG_FORMAT_OPTIONS = ["text", "json"] as const;

export interface SettingFieldProps {
  setting: SettingValueResponse;
  /** The current draft value (undefined when untouched). */
  draft: unknown;
  onDraftChange: (value: unknown) => void;
  label: string;
  /** Per-key hint copy, or null when the key has none. */
  hint: string | null;
  /** Inline validation error from the last save attempt. */
  error?: string;
  /** "Source: default/file/env/db" provenance badge copy. */
  sourceText: string;
  restartRequired: boolean;
}

/** One setting row: label + provenance badges, the kind-matched control
 *  (switch / select / number / text input), hint, and inline error. */
export function SettingField({
  setting,
  draft,
  onDraftChange,
  label,
  hint,
  error,
  sourceText,
  restartRequired,
}: SettingFieldProps) {
  const key = setting.key;
  const value = valueString(draft);
  return (
    <div className="space-y-1.5">
      <div className="flex items-center justify-between gap-3">
        <label className="text-label-md font-label-md uppercase tracking-wider text-on-surface-variant" htmlFor={`setting-${key}`}>
          {label}
        </label>
        <div className="flex items-center gap-1.5">
          <Badge variant="muted">{sourceText}</Badge>
          {restartRequired && <Badge variant="default">{strings.settings.settings.restartRequired}</Badge>}
        </div>
      </div>
      {setting.kind === "bool" ? (
        <div className="flex justify-start">
          <Switch checked={draft === true} onCheckedChange={onDraftChange} label={label} />
        </div>
      ) : setting.kind === "loglevel" ? (
        <Select
          id={`setting-${key}`}
          aria-label={label}
          className="w-full"
          value={value}
          onChange={(event) => onDraftChange(event.target.value)}
          options={LOG_LEVEL_OPTIONS}
        />
      ) : setting.kind === "logformat" ? (
        <Select
          id={`setting-${key}`}
          aria-label={label}
          className="w-full"
          value={value}
          onChange={(event) => onDraftChange(event.target.value)}
          options={LOG_FORMAT_OPTIONS}
        />
      ) : NUMERIC_KINDS.some((numeric) => numeric === setting.kind) ? (
        <Input
          id={`setting-${key}`}
          aria-label={label}
          type="number"
          className="w-full"
          value={value}
          onChange={(event) => onDraftChange(event.target.value)}
        />
      ) : (
        <Input
          id={`setting-${key}`}
          aria-label={label}
          className="w-full"
          value={value}
          onChange={(event) => onDraftChange(event.target.value)}
        />
      )}
      {hint !== null && <p className="text-xs text-on-surface-variant">{hint}</p>}
      {error ? (
        <p role="alert" className="text-xs text-error">
          {error}
        </p>
      ) : null}
    </div>
  );
}
