import { useEffect, useState } from "react";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Input } from "@/components/ui/Input";
import { Select } from "@/components/ui/Select";
import { Switch } from "@/components/ui/Switch";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import { useResetSetting, useUpdateSetting } from "@/hooks/use-settings";
import type { components } from "@/types/api";

type SettingValueResponse = components["schemas"]["SettingValueResponse"];

/** Human labels for the editable registry keys (crates/core/config.rs
 *  `EDITABLE_SETTINGS`) — every registry key has one; unknown keys fall back
 *  to the dotted key itself. */
const SETTING_LABELS: Record<string, string> = {
  "server.name": strings.settings.serverName,
  "auth.session_expiry_hours": strings.settings.settings.sessionExpiry,
  "log_level": strings.settings.logLevel,
  "logging.format": strings.settings.settings.logFormat,
  "activity_feed.retention_days": strings.settings.settings.activityRetention,
  "activity_feed.max_rows": strings.settings.settings.activityMaxRows,
  "downloads.ttl_seconds": strings.settings.settings.downloadTtl,
  "trickplay.enabled": strings.settings.settings.trickplayEnabled,
  "trickplay.jpeg_quality": strings.settings.settings.trickplayQuality,
  "trickplay.max_concurrent": strings.settings.settings.trickplayMaxConcurrent,
  "enrichment.metadata_language": strings.settings.settings.metadataLanguage,
  "enrichment.probe_enabled": strings.settings.settings.probeEnabled,
};

/** Per-key hint copy — only registry keys with one appear here. */
const SETTING_HINTS: Record<string, string> = {
  "auth.session_expiry_hours": strings.settings.settings.sessionExpiryHint,
  "log_level": strings.settings.settings.logLevelHint,
  "logging.format": strings.settings.settings.logFormatHint,
  "activity_feed.retention_days": strings.settings.settings.activityHint,
  "activity_feed.max_rows": strings.settings.settings.activityHint,
  "downloads.ttl_seconds": strings.settings.settings.downloadTtlHint,
  "trickplay.jpeg_quality": strings.settings.settings.trickplayQualityHint,
  "trickplay.max_concurrent": strings.settings.settings.trickplayConcurrentHint,
  "enrichment.metadata_language": strings.settings.settings.metadataLanguageHint,
  "enrichment.probe_enabled": strings.settings.settings.probeHint,
};

/** Provenance label for the `source` field ("default" | "file" | "env" | "db"). */
const SOURCE_LABELS: Record<string, string> = {
  default: strings.settings.settings.sourceDefault,
  file: strings.settings.settings.sourceFile,
  env: strings.settings.settings.sourceEnv,
  db: strings.settings.settings.sourceDb,
};

const NUMERIC_KINDS = ["u64", "u32", "u8", "usize"] as const;

const LOG_LEVEL_OPTIONS = ["trace", "debug", "info", "warn", "error"] as const;

const LOG_FORMAT_OPTIONS = ["text", "json"] as const;

function settingLabel(key: string): string {
  return key in SETTING_LABELS ? SETTING_LABELS[key] : key;
}

function settingHint(key: string): string | null {
  return key in SETTING_HINTS ? SETTING_HINTS[key] : null;
}

/** The value as an editable string — the source of truth for inputs/selects. */
function valueString(value: unknown): string {
  if (typeof value === "string") return value;
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  return "";
}

/** The payload sent to `PUT /settings/{key}` — numbers become JSON numbers. */
function payloadValue(kind: string, draft: unknown): unknown {
  if (kind === "bool") return draft;
  if (NUMERIC_KINDS.some((numeric) => numeric === kind)) return Number(valueString(draft));
  return valueString(draft);
}

function errorMessage(error: unknown): string {
  return isApiError(error) ? error.message : strings.common.unknownError;
}

/** One editable setting card — control per `kind`, provenance + restart
 *  badges, and per-card Save / Reset with an inline error surface. */
export function SettingsRow({ setting }: { setting: SettingValueResponse }) {
  const updateSetting = useUpdateSetting();
  const resetSetting = useResetSetting();
  const label = settingLabel(setting.key);
  const hint = settingHint(setting.key);
  const sourceText = `${strings.settings.settings.source}: ${SOURCE_LABELS[setting.source]}`;
  const [draft, setDraft] = useState<unknown>(setting.value);
  const [touched, setTouched] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // The draft tracks the effective value: after a save/reset the snapshot
  // refetches and the card re-syncs — but only while the draft is untouched.
  // An edit must never be clobbered by another card's refetch (any card's
  // save invalidates the whole settings snapshot).
  useEffect(() => {
    if (!touched) setDraft(setting.value);
  }, [setting.value, touched]);

  const numericEmpty =
    NUMERIC_KINDS.some((numeric) => numeric === setting.kind) &&
    valueString(draft).trim() === "";

  function save() {
    setError(null);
    updateSetting.mutate(
      { key: setting.key, value: payloadValue(setting.kind, draft) },
      {
        onSuccess: () => setTouched(false),
        onError: (err) => setError(errorMessage(err)),
      },
    );
  }

  function reset() {
    setError(null);
    resetSetting.mutate(setting.key, {
      onSuccess: () => setTouched(false),
      onError: (err) => setError(errorMessage(err)),
    });
  }

  const saving = updateSetting.isPending;
  const resetting = resetSetting.isPending;

  return (
    <section className="rounded-xl border border-outline-variant/30 bg-surface-container p-4">
      <div className="flex items-start justify-between gap-4">
        <div className="min-w-0 space-y-1.5">
          <h3 className="text-sm font-medium text-on-surface">{label}</h3>
          {hint !== null && <p className="text-xs text-on-surface-variant">{hint}</p>}
          <div className="flex items-center gap-2">
            <Badge variant="muted">{sourceText}</Badge>
            {setting.restart_required && <Badge variant="default">{strings.settings.settings.restartRequired}</Badge>}
          </div>
        </div>
        <div className="w-56 shrink-0">
          {setting.kind === "bool" ? (
            <div className="flex justify-end">
              <Switch
                checked={draft === true}
                onCheckedChange={(value) => {
                  setDraft(value);
                  setTouched(true);
                }}
                label={label}
              />
            </div>
          ) : setting.kind === "loglevel" ? (
            <Select
              aria-label={label}
              value={valueString(draft)}
              onChange={(event) => {
                setDraft(event.target.value);
                setTouched(true);
              }}
              options={LOG_LEVEL_OPTIONS}
            />
          ) : setting.kind === "logformat" ? (
            <Select
              aria-label={label}
              value={valueString(draft)}
              onChange={(event) => {
                setDraft(event.target.value);
                setTouched(true);
              }}
              options={LOG_FORMAT_OPTIONS}
            />
          ) : NUMERIC_KINDS.some((numeric) => numeric === setting.kind) ? (
            <Input
              aria-label={label}
              type="number"
              value={valueString(draft)}
              onChange={(event) => {
                setDraft(event.target.value);
                setTouched(true);
              }}
            />
          ) : (
            <Input
              aria-label={label}
              value={valueString(draft)}
              onChange={(event) => {
                setDraft(event.target.value);
                setTouched(true);
              }}
            />
          )}
        </div>
      </div>
      <div className="mt-3 flex items-center justify-end gap-2">
        {error !== null && (
          <p role="alert" className="mr-auto text-xs text-error">
            {error}
          </p>
        )}
        <Button variant="outline" size="sm" onClick={reset} disabled={resetting || saving}>
          {resetting ? strings.settings.settings.resetting : strings.settings.settings.reset}
        </Button>
        <Button variant="accent" size="sm" onClick={save} disabled={saving || resetting || numericEmpty}>
          {saving ? strings.settings.settings.saving : strings.settings.save}
        </Button>
      </div>
    </section>
  );
}
