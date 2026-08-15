import { SettingsRow } from "@/pages/admin/settings/SettingsRow";
import type { components } from "@/types/api";

type SettingValueResponse = components["schemas"]["SettingValueResponse"];

/** Playback settings — trickplay and enrichment runtime keys. */
export function PlaybackTab({ settings }: { settings: SettingValueResponse[] }) {
  const entries = settings.filter((setting) => setting.section === "playback");
  return (
    <div className="space-y-4">
      {entries.map((setting) => (
        <SettingsRow key={setting.key} setting={setting} />
      ))}
    </div>
  );
}
