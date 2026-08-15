import { SettingsRow } from "@/pages/admin/settings/SettingsRow";
import type { components } from "@/types/api";

type SettingValueResponse = components["schemas"]["SettingValueResponse"];

/** Downloads settings — offline-cache TTL. */
export function DownloadsTab({ settings }: { settings: SettingValueResponse[] }) {
  const entries = settings.filter((setting) => setting.section === "downloads");
  return (
    <div className="space-y-4">
      {entries.map((setting) => (
        <SettingsRow key={setting.key} setting={setting} />
      ))}
    </div>
  );
}
