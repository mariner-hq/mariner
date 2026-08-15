import { SettingsRow } from "@/pages/admin/settings/SettingsRow";
import type { components } from "@/types/api";

type SettingValueResponse = components["schemas"]["SettingValueResponse"];

/** Session settings — auth/session runtime keys. */
export function SessionTab({ settings }: { settings: SettingValueResponse[] }) {
  const entries = settings.filter((setting) => setting.section === "session");
  return (
    <div className="space-y-4">
      {entries.map((setting) => (
        <SettingsRow key={setting.key} setting={setting} />
      ))}
    </div>
  );
}
