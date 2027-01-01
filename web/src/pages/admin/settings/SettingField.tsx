import { Info } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { Input } from "@/components/ui/Input";
import { SecretInput } from "@/components/ui/SecretInput";
import { ProviderKeyControl } from "@/features/providers/components/ProviderKeyControl";
import type { ProviderValidationState } from "@/features/providers/lib/provider-validation";
import { LanguageSelect } from "@/pages/admin/settings/LanguageSelect";
import { Select, type SelectOption } from "@/components/ui/Select";
import { Switch } from "@/components/ui/Switch";
import { strings } from "@/lib/strings";
import { countryOptions, languageOptions, languageCode } from "@/lib/media-codes";
import { Tooltip } from "@/components/ui/Tooltip";
import {
  NUMERIC_KINDS,
  bytesToGib,
  gibToBytes,
  valueString,
} from "@/pages/admin/settings/setting-values";
import type { components } from "@/types/api";

type SettingValueResponse = components["schemas"]["SettingValueResponse"];

const LOG_LEVEL_OPTIONS = ["trace", "debug", "info", "warn", "error"] as const;

const LOG_FORMAT_OPTIONS = ["text", "json"] as const;

export interface SettingFieldProps {
  setting: SettingValueResponse;
  /** undefined when untouched. */
  draft: unknown;
  onDraftChange: (value: unknown) => void;
  label: string;
  hint: string | null;
  error?: string;
  /** "Source: default/file/env/db" provenance badge copy. */
  sourceText: string;
  /** When present, the field renders a dropdown instead of a text input. */
  options?: readonly SelectOption[];
  /** Live provider-key test state and handler; only provider secrets pass it. */
  providerTest?: {
    state: ProviderValidationState;
    onTest: () => void;
  };
}

/** One setting row: label, hint tooltip and source badge on the left, the
 *  kind-matched control on the right, and inline error beneath. */
export function SettingField({
  setting,
  draft,
  onDraftChange,
  label,
  hint,
  error,
  sourceText,
  options,
  providerTest,
}: SettingFieldProps) {
  const key = setting.key;
  const value = valueString(draft);
  const region = key === "enrichment.metadata_language" ? value.match(/[-_]([a-z]{2})$/i)?.[1]?.toUpperCase() : undefined;
  return (
    <div className="space-y-1.5">
      <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1.5">
        <div className="flex min-w-0 flex-wrap items-center gap-1.5">
          <label
            id={`setting-${key}-label`}
            className="text-label-md font-label-md uppercase tracking-wider text-on-surface-variant"
            htmlFor={`setting-${key}`}
          >
            {label}
          </label>
          {hint !== null && (
            <Tooltip content={hint} side="top">
              <button
                type="button"
                aria-label={`${strings.common.moreInfo}: ${label}`}
                className="shrink-0 text-on-surface-variant/60 transition-colors hover:text-on-surface"
              >
                <Info className="h-3.5 w-3.5" aria-hidden="true" />
              </button>
            </Tooltip>
          )}
          <Badge variant="muted">{sourceText}</Badge>
        </div>
        {setting.kind === "bool" ? (
          <Switch checked={draft === true} onCheckedChange={onDraftChange} label={label} />
        ) : setting.kind === "loglevel" ? (
          <Select
            id={`setting-${key}`}
            aria-label={label}
            className="min-w-36 shrink-0"
            value={value}
            onChange={(event) => onDraftChange(event.target.value)}
            options={LOG_LEVEL_OPTIONS}
          />
        ) : setting.kind === "logformat" ? (
          <Select
            id={`setting-${key}`}
            aria-label={label}
            className="min-w-36 shrink-0"
            value={value}
            onChange={(event) => onDraftChange(event.target.value)}
            options={LOG_FORMAT_OPTIONS}
          />
        ) : key === "enrichment.metadata_language" ? (
          <div className="flex flex-wrap gap-2">
            <Select
              id={`setting-${key}`}
              aria-label={label}
              options={languageOptions}
              value={languageCode(value)}
              placeholder={strings.common.none}
              onChange={({ target }) => onDraftChange(target.value && region ? `${target.value}-${region}` : target.value)}
            />
            <Select
              aria-label={`${label}: ${strings.browse.filterCountry}`}
              disabled={!value}
              options={countryOptions}
              value={region ?? ""}
              placeholder={strings.common.none}
              onChange={(event) => onDraftChange([languageCode(value), event.target.value].filter(Boolean).join("-"))}
            />
          </div>
        ) : setting.kind === "languagelist" ? (
          <LanguageSelect
            id={`setting-${key}`}
            aria-label={label}
            value={
              Array.isArray(draft)
                ? (draft as string[])
                : Array.isArray(setting.value)
                  ? (setting.value as string[])
                  : []
            }
            onChange={onDraftChange}
            className="shrink-0"
          />
        ) : setting.kind === "secret" ? (
          providerTest !== undefined ? (
            <ProviderKeyControl
              id={`setting-${key}`}
              label={label}
              labelledBy={`setting-${key}-label`}
              value={value}
              onChange={onDraftChange}
              isSet={setting.is_set}
              state={providerTest.state}
              onTest={providerTest.onTest}
              errorMessage={error}
              storedStatus={setting.credential_status ?? undefined}
              className="w-64 shrink-0"
            />
          ) : (
            <SecretInput
              id={`setting-${key}`}
              aria-label={label}
              value={value}
              onChange={onDraftChange}
              isSet={setting.is_set}
              className="w-56 shrink-0"
            />
          )
        ) : options !== undefined ? (
          <Select
            id={`setting-${key}`}
            aria-label={label}
            className="min-w-36 shrink-0"
            value={value}
            onChange={(event) => onDraftChange(event.target.value)}
            options={options}
          />
        ) : setting.kind === "bytes" ? (
          <div className="flex w-40 shrink-0 items-center gap-2">
            <Input
              id={`setting-${key}`}
              aria-label={label}
              type="number"
              min={0}
              step="0.5"
              className="w-full"
              value={value === "" ? "" : bytesToGib(value)}
              onChange={(event) =>
                onDraftChange(event.target.value === "" ? "" : gibToBytes(event.target.value))
              }
            />
            <span className="text-label-md text-on-surface-variant">
              {strings.settings.settings.gibUnit}
            </span>
          </div>
        ) : NUMERIC_KINDS.some((numeric) => numeric === setting.kind) ? (
          <Input
            id={`setting-${key}`}
            aria-label={label}
            type="number"
            className="w-32 shrink-0"
            value={value}
            onChange={(event) => onDraftChange(event.target.value)}
          />
        ) : (
          <Input
            id={`setting-${key}`}
            aria-label={label}
            className="w-56 shrink-0"
            value={value}
            onChange={(event) => onDraftChange(event.target.value)}
          />
        )}
      </div>
      {error && providerTest === undefined ? (
        <p id={`setting-${key}-error`} role="alert" className="text-xs text-error">
          {error}
        </p>
      ) : null}
    </div>
  );
}
