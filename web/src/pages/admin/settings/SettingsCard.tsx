import { useEffect, useState, type ReactNode } from "react";
import type { LucideIcon } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Input } from "@/components/ui/Input";
import { Select } from "@/components/ui/Select";
import { Switch } from "@/components/ui/Switch";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import { useResetSetting, useUpdateSetting } from "@/hooks/use-settings";
import { settingLabel } from "@/pages/admin/settings/settings-labels";
import type { components } from "@/types/api";

type SettingValueResponse = components["schemas"]["SettingValueResponse"];

/** Per-key hint copy — only registry keys with one appear here. */
const SETTING_HINTS: Record<string, string> = {
  "oidc.auto_provision": strings.settings.settings.autoProvisionHint,
  "auth.session_expiry_hours": strings.settings.settings.sessionExpiryHint,
  "log_level": strings.settings.settings.logLevelHint,
  "logging.format": strings.settings.settings.logFormatHint,
  "activity_feed.retention_days": strings.settings.settings.activityHint,
  "activity_feed.max_rows": strings.settings.settings.activityHint,
  "downloads.ttl_seconds": strings.settings.settings.downloadTtlHint,
  "trickplay.jpeg_quality": strings.settings.settings.trickplayQualityHint,
  "trickplay.max_concurrent": strings.settings.settings.trickplayConcurrentHint,
  "trickplay.interval_seconds": strings.settings.settings.trickplayGeometryHint,
  "trickplay.thumb_width": strings.settings.settings.trickplayGeometryHint,
  "trickplay.thumb_height": strings.settings.settings.trickplayGeometryHint,
  "trickplay.tile_columns": strings.settings.settings.trickplayGeometryHint,
  "trickplay.ffmpeg_threads": strings.settings.settings.trickplayThreadsHint,
  "trickplay.filter_threads": strings.settings.settings.trickplayThreadsHint,
  "hls.segment_ttl_seconds": strings.settings.settings.hlsTtlHint,
  "hls.max_concurrent_sessions": strings.settings.settings.hlsMaxConcurrentSessionsHint,
  "enrichment.metadata_language": strings.settings.settings.metadataLanguageHint,
  "enrichment.probe_enabled": strings.settings.settings.probeHint,
  "enrichment.max_concurrent": strings.settings.settings.enrichmentMaxConcurrentHint,
  "enrichment.per_item_timeout_seconds": strings.settings.settings.enrichmentPerItemTimeoutHint,
  "enrichment.probe_max_concurrent": strings.settings.settings.enrichmentProbeMaxConcurrentHint,
  "enrichment.probe_timeout_seconds": strings.settings.settings.enrichmentProbeTimeoutHint,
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

export interface SettingsCardProps {
  /** Card title — rendered in the icon header (e.g. "Server"). */
  title: string;
  icon: LucideIcon;
  /** The editable settings this card owns, in display order. */
  settings: SettingValueResponse[];
  /** Extra content rendered below the fields (read-only rows, danger zones…). */
  children?: ReactNode;
}

/** One settings card — icon header, labeled fields, and a footer Save/Reset
 *  that commits every dirty field in the card (matches the general-settings
 *  screen export: Server / Session / Sign-in / Logging cards). */
export function SettingsCard({ title, icon: Icon, settings, children }: SettingsCardProps) {
  const updateSetting = useUpdateSetting();
  const resetSetting = useResetSetting();
  const [drafts, setDrafts] = useState<Record<string, unknown>>({});
  const [touched, setTouched] = useState<Record<string, boolean>>({});
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [saving, setSaving] = useState(false);
  const [resetting, setResetting] = useState(false);

  // The drafts track the effective values: after a save/reset the snapshot
  // refetches and untouched drafts re-sync. A touched draft is never
  // clobbered by another card's refetch (any card's save invalidates the
  // whole settings snapshot).
  useEffect(() => {
    setDrafts((prev) => {
      const next: Record<string, unknown> = { ...prev };
      for (const setting of settings) {
        if (!touched[setting.key]) next[setting.key] = setting.value;
      }
      return next;
    });
  }, [settings, touched]);

  const dirty = settings.filter(
    (setting) => touched[setting.key] && valueString(drafts[setting.key]) !== valueString(setting.value),
  );
  const numericEmpty = settings.some(
    (setting) =>
      NUMERIC_KINDS.some((numeric) => numeric === setting.kind) &&
      touched[setting.key] &&
      valueString(drafts[setting.key]).trim() === "",
  );
  const busy = saving || resetting;

  // Cards with many fields (Playback: 9 trickplay knobs, Enrichment: 6)
  // lay fields out two-up so the card stays compact; small cards keep the
  // stacked form look.
  const fieldsClass = settings.length > 3 ? "grid gap-x-5 gap-y-5 sm:grid-cols-2" : "space-y-5";

  function draft(key: string): unknown {
    return key in drafts ? drafts[key] : undefined;
  }

  async function save() {
    if (dirty.length === 0 || busy) return;
    setSaving(true);
    setErrors({});
    const nextErrors: Record<string, string> = {};
    let ok = true;
    for (const setting of dirty) {
      try {
        await updateSetting.mutateAsync({
          key: setting.key,
          value: payloadValue(setting.kind, draft(setting.key)),
        });
      } catch (err) {
        ok = false;
        nextErrors[setting.key] = errorMessage(err);
      }
    }
    if (ok) setTouched({});
    setErrors(nextErrors);
    setSaving(false);
  }

  async function reset() {
    if (busy) return;
    setResetting(true);
    setErrors({});
    // Remove every DB override in the card and drop the dirty drafts; the
    // refetched snapshot re-syncs the fields to file/env/default values.
    const overridden = settings.filter((setting) => setting.source === "db");
    const nextErrors: Record<string, string> = {};
    let ok = true;
    for (const setting of overridden) {
      try {
        await resetSetting.mutateAsync(setting.key);
      } catch (err) {
        ok = false;
        nextErrors[setting.key] = errorMessage(err);
      }
    }
    if (ok) setTouched({});
    setErrors(nextErrors);
    setResetting(false);
  }

  return (
    <section aria-label={title} className="flex flex-col rounded-xl border border-outline-variant/30 bg-surface-container">
      <header className="flex items-center gap-3 border-b border-outline-variant/30 px-5 py-4">
        <Icon className="h-5 w-5 shrink-0 text-accent-sea-glass" aria-hidden="true" />
        <h2 className="text-headline-md font-headline-md text-on-surface">{title}</h2>
      </header>

      <div className="flex-1 space-y-5 px-5 py-5">
        <div className={fieldsClass}>
          {settings.map((setting) => {
            const key = setting.key;
            const label = settingLabel(key);
            const hint = key in SETTING_HINTS ? SETTING_HINTS[key] : null;
            const error = errors[key];
            const sourceText = `${strings.settings.settings.source}: ${SOURCE_LABELS[setting.source]}`;
            return (
              <div key={key} className="space-y-1.5">
                <div className="flex items-center justify-between gap-3">
                  <label className="text-label-md font-label-md uppercase tracking-wider text-on-surface-variant" htmlFor={`setting-${key}`}>
                    {label}
                  </label>
                  <div className="flex items-center gap-1.5">
                    <Badge variant="muted">{sourceText}</Badge>
                    {setting.restart_required && <Badge variant="default">{strings.settings.settings.restartRequired}</Badge>}
                  </div>
                </div>
                {setting.kind === "bool" ? (
                  <div className="flex justify-start">
                    <Switch
                      checked={draft(key) === true}
                      onCheckedChange={(value) => {
                        setDrafts((prev) => ({ ...prev, [key]: value }));
                        setTouched((prev) => ({ ...prev, [key]: true }));
                      }}
                      label={label}
                    />
                  </div>
                ) : setting.kind === "loglevel" ? (
                  <Select
                    id={`setting-${key}`}
                    aria-label={label}
                    className="w-full"
                    value={valueString(draft(key))}
                    onChange={(event) => {
                      setDrafts((prev) => ({ ...prev, [key]: event.target.value }));
                      setTouched((prev) => ({ ...prev, [key]: true }));
                    }}
                    options={LOG_LEVEL_OPTIONS}
                  />
                ) : setting.kind === "logformat" ? (
                  <Select
                    id={`setting-${key}`}
                    aria-label={label}
                    className="w-full"
                    value={valueString(draft(key))}
                    onChange={(event) => {
                      setDrafts((prev) => ({ ...prev, [key]: event.target.value }));
                      setTouched((prev) => ({ ...prev, [key]: true }));
                    }}
                    options={LOG_FORMAT_OPTIONS}
                  />
                ) : NUMERIC_KINDS.some((numeric) => numeric === setting.kind) ? (
                  <Input
                    id={`setting-${key}`}
                    aria-label={label}
                    type="number"
                    className="w-full"
                    value={valueString(draft(key))}
                    onChange={(event) => {
                      setDrafts((prev) => ({ ...prev, [key]: event.target.value }));
                      setTouched((prev) => ({ ...prev, [key]: true }));
                    }}
                  />
                ) : (
                  <Input
                    id={`setting-${key}`}
                    aria-label={label}
                    className="w-full"
                    value={valueString(draft(key))}
                    onChange={(event) => {
                      setDrafts((prev) => ({ ...prev, [key]: event.target.value }));
                      setTouched((prev) => ({ ...prev, [key]: true }));
                    }}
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
          })}
        </div>
        {children}
      </div>

      {settings.length > 0 && (
        <footer className="flex items-center justify-between gap-3 rounded-b-xl border-t border-outline-variant/30 bg-surface-container-low px-5 py-3.5">
          <p className="text-xs text-on-surface-variant">
            {dirty.length > 0 ? strings.settings.changesToApply(dirty.length) : strings.settings.allSaved}
          </p>
          <div className="flex shrink-0 items-center gap-2">
            <Button variant="outline" size="sm" onClick={() => void reset()} disabled={busy}>
              {resetting ? strings.settings.settings.resetting : strings.settings.settings.reset}
            </Button>
            <Button variant="accent" size="sm" onClick={() => void save()} disabled={busy || dirty.length === 0 || numericEmpty}>
              {saving ? strings.settings.settings.saving : strings.settings.save}
            </Button>
          </div>
        </footer>
      )}
    </section>
  );
}
