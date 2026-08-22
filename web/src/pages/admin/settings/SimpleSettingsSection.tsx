import { useEffect, useState } from "react";
import { Info } from "lucide-react";
import { Badge } from "@/components/ui/Badge";
import { Button } from "@/components/ui/Button";
import { Input } from "@/components/ui/Input";
import { Switch } from "@/components/ui/Switch";
import { Tooltip } from "@/components/ui/Tooltip";
import { useUpdateSetting } from "@/hooks/use-settings";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import {
  simpleDisplayValue,
  simplePayloadValue,
  type SimpleSettingDef,
} from "@/pages/admin/settings/simple-settings";
import { valueString } from "@/pages/admin/settings/setting-values";
import type { components } from "@/types/api";

type SettingValueResponse = components["schemas"]["SettingValueResponse"];

function errorMessage(error: unknown): string {
  return isApiError(error) ? error.message : strings.common.unknownError;
}

export interface SimpleSettingsSectionProps {
  title: string;
  /** The simple-mode row defs this section owns, in display order. */
  defs: SimpleSettingDef[];
  /** The editable snapshot entries for this section's keys. */
  settings: SettingValueResponse[];
}

/** One simple-mode section — a plain title, friendly rows (label + a hover
 *  tooltip with the plain-language explanation left, control right), and a
 *  footer Save that commits every dirty row. Deliberately no source badges
 *  or Reset: simple mode hides technical concepts. */
export function SimpleSettingsSection({ title, defs, settings }: SimpleSettingsSectionProps) {
  const updateSetting = useUpdateSetting();
  const [drafts, setDrafts] = useState<Record<string, unknown>>({});
  const [touched, setTouched] = useState<Record<string, boolean>>({});
  const [errors, setErrors] = useState<Record<string, string | undefined>>({});
  const [saving, setSaving] = useState(false);
  // True after a successful save that included at least one restart-required
  // field — the section footer shows a single "Restart required" badge next
  // to "All changes are saved" until the user edits a row again.
  const [justSavedRestartRequired, setJustSavedRestartRequired] = useState(false);

  // Drafts track the displayed values: after a save the snapshot refetches
  // and untouched drafts re-sync. A touched draft is never clobbered by
  // another section's refetch (any save invalidates the whole snapshot).
  useEffect(() => {
    setDrafts((prev) => {
      const next: Record<string, unknown> = { ...prev };
      for (const def of defs) {
        const setting = settings.find((entry) => entry.key === def.key);
        if (setting !== undefined && !touched[def.key]) {
          // Toggles keep the raw boolean (the Switch + dirty check compare
          // booleans); everything else keeps the display string.
          next[def.key] = def.kind === "toggle" ? setting.value : simpleDisplayValue(def, setting.value);
        }
      }
      return next;
    });
  }, [defs, settings, touched]);

  function isDirty(def: SimpleSettingDef, setting: SettingValueResponse): boolean {
    if (!touched[def.key]) return false;
    if (def.kind === "toggle") return drafts[def.key] !== setting.value;
    return valueString(drafts[def.key]) !== simpleDisplayValue(def, setting.value);
  }

  const dirtyCount = settings.filter((setting) => {
    const def = defs.find((entry) => entry.key === setting.key);
    return def !== undefined && isDirty(def, setting);
  }).length;
  const numericEmpty = settings.some((setting) => {
    const def = defs.find((entry) => entry.key === setting.key);
    return (
      def !== undefined &&
      def.kind !== "toggle" &&
      touched[def.key] &&
      valueString(drafts[def.key]).trim() === ""
    );
  });

  async function save() {
    if (dirtyCount === 0 || saving) return;
    setSaving(true);
    setErrors({});
    const nextErrors: Record<string, string> = {};
    let ok = true;
    let savedRestartRequired = false;
    for (const def of defs) {
      const setting = settings.find((entry) => entry.key === def.key);
      if (setting === undefined || !isDirty(def, setting)) continue;
      try {
        await updateSetting.mutateAsync({ key: def.key, value: simplePayloadValue(def, setting, drafts[def.key]) });
        if (setting.restart_required) savedRestartRequired = true;
      } catch (err) {
        ok = false;
        nextErrors[def.key] = errorMessage(err);
      }
    }
    if (ok) {
      setTouched({});
      setJustSavedRestartRequired(savedRestartRequired);
    }
    setErrors(nextErrors);
    setSaving(false);
  }

  return (
    <section aria-label={title} className="flex flex-col rounded-xl border border-outline-variant/30 bg-surface-container">
      <header className="border-b border-outline-variant/30 px-5 py-4">
        <h2 className="text-headline-md font-headline-md text-on-surface">{title}</h2>
      </header>

      <div className="flex-1 space-y-3 px-5 py-5">
        {defs.map((def) => {
          const setting = settings.find((entry) => entry.key === def.key);
          if (setting === undefined) return null;
          const draft = drafts[def.key];
          const error = errors[def.key];
          return (
            <div key={def.key}>
              <div className="flex items-center justify-between gap-4 rounded-lg border border-outline-variant/30 bg-surface px-3.5 py-2.5">
                <div className="flex min-w-0 items-center gap-1.5">
                  <p className="text-sm font-medium text-on-surface">{def.label}</p>
                  <Tooltip content={def.description} side="top">
                    <button
                      type="button"
                      aria-label={strings.common.moreInfo}
                      className="shrink-0 text-on-surface-variant/60 transition-colors hover:text-on-surface"
                    >
                      <Info className="h-3.5 w-3.5" aria-hidden="true" />
                    </button>
                  </Tooltip>
                </div>
                {def.kind === "toggle" ? (
                  <Switch
                    checked={draft === true}
                    label={def.label}
                    onCheckedChange={(checked) => {
                      // Editing any row drops the section's just-saved restart badge.
                      setJustSavedRestartRequired(false);
                      setDrafts((prev) => ({ ...prev, [def.key]: checked }));
                      setTouched((prev) => ({ ...prev, [def.key]: true }));
                    }}
                  />
                ) : (
                  <Input
                    aria-label={def.label}
                    type={def.kind === "text" ? "text" : "number"}
                    className={def.kind === "text" ? "w-56 shrink-0" : "w-32 shrink-0"}
                    value={valueString(draft)}
                    onChange={(event) => {
                      // Editing any row drops the section's just-saved restart badge.
                      setJustSavedRestartRequired(false);
                      setDrafts((prev) => ({ ...prev, [def.key]: event.target.value }));
                      setTouched((prev) => ({ ...prev, [def.key]: true }));
                    }}
                  />
                )}
              </div>
              {error !== undefined && (
                <p role="alert" className="mt-1 px-1 text-xs text-error">
                  {error}
                </p>
              )}
            </div>
          );
        })}
      </div>

      <footer className="flex items-center justify-between gap-3 rounded-b-xl border-t border-outline-variant/30 bg-surface-container-low px-5 py-3.5">
        <div className="flex items-center gap-2">
          <p className="text-xs text-on-surface-variant">
            {dirtyCount > 0 ? strings.settings.changesToApply(dirtyCount) : strings.settings.allSaved}
          </p>
          {justSavedRestartRequired && dirtyCount === 0 && (
            <Badge variant="default">{strings.settings.settings.restartRequired}</Badge>
          )}
        </div>
        <Button variant="accent" size="sm" onClick={() => void save()} disabled={saving || dirtyCount === 0 || numericEmpty}>
          {saving ? strings.settings.settings.saving : strings.settings.save}
        </Button>
      </footer>
    </section>
  );
}
