import type { Dispatch, SetStateAction } from "react";
import { Switch } from "@/components/ui/switch";
import { strings } from "@/lib/strings";
import { SettingsRow } from "@/pages/admin/settings/settings-row";

export interface PowerTabProps {
  powerSave: boolean;
  setPowerSave: Dispatch<SetStateAction<boolean>>;
  offHours: boolean;
  setOffHours: Dispatch<SetStateAction<boolean>>;
}

/** Power settings — idle sleep and transcode off-hours. */
export function PowerTab({ powerSave, setPowerSave, offHours, setOffHours }: PowerTabProps) {
  return (
    <>
      <SettingsRow label={strings.settings.powerSave}>
        <Switch checked={powerSave} onCheckedChange={setPowerSave} label={strings.settings.powerSave} />
      </SettingsRow>
      <SettingsRow label={strings.settings.transcodeOffHours}>
        <Switch checked={offHours} onCheckedChange={setOffHours} label={strings.settings.transcodeOffHours} />
      </SettingsRow>
    </>
  );
}
