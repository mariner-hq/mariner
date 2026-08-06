import type { Dispatch, SetStateAction } from "react";
import { FIELD_INPUT_CLASSES as adminInputClasses } from "@/lib/constants";
import { Switch } from "@/components/ui/switch";
import { strings } from "@/lib/strings";
import { SettingsRow } from "@/pages/admin/settings/settings-row";

export interface GeneralTabProps {
  serverName: string;
  setServerName: Dispatch<SetStateAction<string>>;
  scanOnBoot: boolean;
  setScanOnBoot: Dispatch<SetStateAction<boolean>>;
}

/** General settings — server name and startup scan. */
export function GeneralTab({ serverName, setServerName, scanOnBoot, setScanOnBoot }: GeneralTabProps) {
  return (
    <>
      <div className="space-y-2">
        <label htmlFor="server-name" className="block text-label-md uppercase tracking-wider text-on-surface-variant">
          {strings.settings.serverName}
        </label>
        <input id="server-name" value={serverName} onChange={(event) => setServerName(event.target.value)} className={adminInputClasses} />
      </div>
      <SettingsRow label={strings.settings.scanOnBoot}>
        <Switch checked={scanOnBoot} onCheckedChange={setScanOnBoot} label={strings.settings.scanOnBoot} />
      </SettingsRow>
    </>
  );
}
