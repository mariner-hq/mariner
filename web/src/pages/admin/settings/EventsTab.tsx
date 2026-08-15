import { SettingsRow } from "@/pages/admin/settings/SettingsRow";
import type { components } from "@/types/api";

type SettingValueResponse = components["schemas"]["SettingValueResponse"];

/** Events settings — activity-feed retention policy. */
export function EventsTab({ settings }: { settings: SettingValueResponse[] }) {
  const entries = settings.filter((setting) => setting.section === "events");
  return (
    <div className="space-y-4">
      {entries.map((setting) => (
        <SettingsRow key={setting.key} setting={setting} />
      ))}
    </div>
  );
}
