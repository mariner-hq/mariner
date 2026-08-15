import { SettingsRow } from "@/pages/admin/settings/SettingsRow";
import type { components } from "@/types/api";

type SettingValueResponse = components["schemas"]["SettingValueResponse"];

/** Logging settings — verbosity (hot) and format (restart). */
export function LoggingTab({ settings }: { settings: SettingValueResponse[] }) {
  const entries = settings.filter((setting) => setting.section === "logging");
  return (
    <div className="space-y-4">
      {entries.map((setting) => (
        <SettingsRow key={setting.key} setting={setting} />
      ))}
    </div>
  );
}
