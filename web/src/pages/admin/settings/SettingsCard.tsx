import { useEffect, useState, type ReactNode } from "react";
import type { LucideIcon } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import type { SelectOption } from "@/components/ui/Select";
import { apiErrorMessage, isApiError } from "@/lib/api";
import { SUPPORTED_LOCALES } from "@/lib/i18n/locales";
import { strings } from "@/lib/strings";
import { useResetSetting, useUpdateSetting } from "@/hooks/use-settings";
import { useProviderKeyValidation } from "@/features/providers/hooks/use-provider-key-validation";
import { keyedProviderForSettingKey } from "@/features/providers/lib/provider-validation";
import {
  SETTING_HINTS,
  SOURCE_LABELS,
  settingLabel,
} from "@/pages/admin/settings/settings-labels";
import { SettingField } from "@/pages/admin/settings/SettingField";
import { NUMERIC_KINDS, payloadValue, valueString } from "@/pages/admin/settings/setting-values";
import {
  hardwareDriverOptions,
  hardwareDriverToggleKey,
  isHardwareDriverKey,
  type HardwareDevice,
} from "@/pages/admin/settings/hardware-devices";
import type { components } from "@/types/api";

type SettingValueResponse = components["schemas"]["SettingValueResponse"];

/** Select options for `hls.output_video_codec` — the registry kind is String but
 *  the valid values are fixed, so a dropdown beats a text input. */
const HLS_OUTPUT_CODEC_OPTIONS: readonly SelectOption[] = [
  { value: "h264", label: "h264" },
  { value: "hevc", label: "hevc" },
  { value: "av1", label: "av1" },
];

/** Interface-language server default: only the locales the UI ships. */
const DEFAULT_LANGUAGE_OPTIONS: readonly SelectOption[] = SUPPORTED_LOCALES.map((meta) => ({
  value: meta.code,
  label: meta.nativeName,
}));

/** Dependent fields hidden until their parent toggle is on. */
const REVEAL_TOGGLE: Record<string, string | undefined> = {
  "providers.tmdb.key": "providers.tmdb.enabled",
  "providers.tvdb.key": "providers.tvdb.enabled",
  "subtitles.opensubtitles.api_key": "subtitles.opensubtitles.enabled",
  "subtitles.subdl.api_key": "subtitles.subdl.enabled",
};

const PARENT_TO_CHILD: Record<string, string | undefined> = Object.entries(REVEAL_TOGGLE).reduce(
  (acc, [child, parent]) => {
    if (parent) acc[parent] = child;
    return acc;
  },
  {} as Record<string, string | undefined>,
);

function errorMessage(error: unknown): string {
  return isApiError(error) ? apiErrorMessage(error) : strings.common.unknownError;
}

export interface SettingsCardProps {
  title: string;
  icon: LucideIcon;
  settings: SettingValueResponse[];
  /** Detected acceleration devices — drives the Hardware driver dropdowns. */
  hardwareDevices?: HardwareDevice[];
  /** Lay fields one-per-row. The Hardware card sets this so its toggle → driver
   *  rows never reflow when a dropdown appears. */
  stacked?: boolean;
  children?: ReactNode;
}

/** One settings card — icon header, labeled fields, and a footer Save/Reset
 *  that commits every dirty field in the card. */
export function SettingsCard({ title, icon: Icon, settings, hardwareDevices, stacked, children }: SettingsCardProps) {
  const updateSetting = useUpdateSetting();
  const resetSetting = useResetSetting();
  const providerValidation = useProviderKeyValidation();
  const [drafts, setDrafts] = useState<Record<string, unknown>>({});
  const [touched, setTouched] = useState<Record<string, boolean>>({});
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [saving, setSaving] = useState(false);
  const [resetting, setResetting] = useState(false);
  // True after a save that included a restart-required field — shows one badge
  // until the user edits or resets.
  const [justSavedRestartRequired, setJustSavedRestartRequired] = useState(false);

  // Drafts track effective values: a save/reset re-syncs untouched drafts, while
  // a touched draft survives another card's refetch (a save invalidates all).
  useEffect(() => {
    setDrafts((prev) => {
      const next: Record<string, unknown> = { ...prev };
      for (const setting of settings) {
        if (!touched[setting.key]) next[setting.key] = setting.value;
      }
      return next;
    });
  }, [settings, touched]);

  const dirty = settings.filter((setting) => {
    if (!touched[setting.key]) return false;
    if (valueString(drafts[setting.key]) !== valueString(setting.value)) return true;
    // A stored secret is never echoed (snapshot is null), so clearing it counts
    // as a change even though "" === "".
    return setting.kind === "secret" && setting.is_set && valueString(drafts[setting.key]) === "";
  });
  const numericEmpty = settings.some(
    (setting) =>
      NUMERIC_KINDS.some((numeric) => numeric === setting.kind) &&
      touched[setting.key] &&
      valueString(drafts[setting.key]).trim() === "",
  );
  const busy = saving || resetting;

  // Cards with many fields lay them out two-up; a `stacked` card (Hardware)
  // never uses the grid so toggle → driver rows don't reflow.
  const fieldsClass = stacked
    ? "space-y-5"
    : settings.length > 3
      ? "grid gap-x-5 gap-y-5 sm:grid-cols-2"
      : "space-y-5";

  function draft(key: string): unknown {
    return key in drafts ? drafts[key] : undefined;
  }

  async function save() {
    if (dirty.length === 0 || busy) return;
    setSaving(true);
    setErrors({});
    const nextErrors: Record<string, string> = {};
    let ok = true;
    let savedRestartRequired = false;
    for (const setting of dirty) {
      try {
        await updateSetting.mutateAsync({
          key: setting.key,
          value: payloadValue(setting.kind, draft(setting.key)),
        });
        if (setting.restart_required) savedRestartRequired = true;
        const provider = keyedProviderForSettingKey(setting.key);
        if (provider !== null) providerValidation.reset(provider);
      } catch (err) {
        ok = false;
        nextErrors[setting.key] = errorMessage(err);
      }
    }
    if (ok) {
      setTouched({});
      setJustSavedRestartRequired(savedRestartRequired);
    }
    setErrors(nextErrors);
    setSaving(false);
  }

  async function reset() {
    if (busy) return;
    setResetting(true);
    setErrors({});
    // Remove every DB override; the refetched snapshot re-syncs the fields.
    const overridden = settings.filter((setting) => setting.source === "db");
    const nextErrors: Record<string, string> = {};
    let ok = true;
    for (const setting of overridden) {
      try {
        await resetSetting.mutateAsync(setting.key);
        const provider = keyedProviderForSettingKey(setting.key);
        if (provider !== null) providerValidation.reset(provider);
      } catch (err) {
        ok = false;
        nextErrors[setting.key] = errorMessage(err);
      }
    }
    if (ok) {
      setTouched({});
      // Reset clears the just-saved restart badge (values reverted).
      setJustSavedRestartRequired(false);
    }
    setErrors(nextErrors);
    setResetting(false);
  }

  function toggleOn(key: string): boolean {
    const value = key in drafts ? drafts[key] : settings.find((entry) => entry.key === key)?.value;
    return value === true;
  }

  function renderField(setting: SettingValueResponse) {
    const key = setting.key;
    const label = settingLabel(key);
    const hint = key in SETTING_HINTS ? SETTING_HINTS[key] : null;
    const current = key in drafts ? drafts[key] : setting.value;
    const options = isHardwareDriverKey(key)
      ? hardwareDriverOptions(hardwareDevices ?? [], valueString(current))
      : key === "hls.output_video_codec"
        ? HLS_OUTPUT_CODEC_OPTIONS
        : key === "server.default_language"
          ? DEFAULT_LANGUAGE_OPTIONS
          : undefined;
    const provider = keyedProviderForSettingKey(key);
    const providerTest =
      provider === null
        ? undefined
        : {
            state: providerValidation.states[provider],
            onTest: () => void providerValidation.testKey(provider, valueString(current)),
          };
    return (
      <SettingField
        key={key}
        setting={setting}
        draft={draft(key)}
        onDraftChange={(value) => {
          setJustSavedRestartRequired(false);
          setDrafts((prev) => ({ ...prev, [key]: value }));
          setTouched((prev) => ({ ...prev, [key]: true }));
          if (provider !== null) providerValidation.reset(provider);
        }}
        label={label}
        hint={hint}
        error={errors[key]}
        sourceText={`${strings.settings.settings.source}: ${SOURCE_LABELS[setting.source]}`}
        options={options}
        providerTest={providerTest}
      />
    );
  }

  return (
    <section aria-label={title} className="settings-card flex flex-col rounded-xl border border-outline-variant/30 bg-surface-container">
      <header className="flex items-center gap-3 border-b chrome-border px-6 py-5">
        <Icon className="size-10 shrink-0 rounded-xl bg-accent-sea-glass/10 p-2.5 text-accent-sea-glass" aria-hidden="true" />
        <h2 className="text-headline-md font-headline-md text-on-surface">{title}</h2>
      </header>

      <div className="flex-1 space-y-5 px-5 py-5">
        <div className={fieldsClass}>
          {settings.map((setting) => {
            const key = setting.key;
            // A revealed child (provider API key) renders inside its parent row.
            if (REVEAL_TOGGLE[key] !== undefined) return null;
            const childKey = PARENT_TO_CHILD[key];
            if (childKey !== undefined) {
              const childSetting = settings.find((entry) => entry.key === childKey);
              // A provider occupies a full row: toggle left, API key right.
              // Toggle off → only the toggle shows.
              return (
                <div
                  key={key}
                  className="grid gap-x-5 gap-y-5 sm:col-span-2 sm:grid-cols-2"
                >
                  {renderField(setting)}
                  {childSetting && toggleOn(key) ? renderField(childSetting) : null}
                </div>
              );
            }
            // Hardware driver rows only show while their toggle is on.
            const toggleKey = hardwareDriverToggleKey(key);
            if (toggleKey !== null && !toggleOn(toggleKey)) return null;
            return renderField(setting);
          })}
        </div>
        {children}
      </div>

      {settings.length > 0 && (
        <footer className="flex items-center justify-between gap-3 rounded-b-xl border-t border-outline-variant/30 bg-surface-container-low px-5 py-3.5">
          <div className="flex items-center gap-2">
            <p className="text-xs text-on-surface-variant">
              {dirty.length > 0 ? strings.settings.changesToApply(dirty.length) : strings.settings.allSaved}
            </p>
            {justSavedRestartRequired && dirty.length === 0 && (
              <Badge variant="default">{strings.settings.settings.restartRequired}</Badge>
            )}
          </div>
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
