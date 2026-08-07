import type { Dispatch, SetStateAction } from "react";
import { Select } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { strings } from "@/lib/strings";
import { SettingsRow } from "@/pages/admin/settings/settings-row";

export interface DownloadsTabProps {
  cacheLimit: string;
  setCacheLimit: Dispatch<SetStateAction<string>>;
  keepDays: string;
  setKeepDays: Dispatch<SetStateAction<string>>;
  mobileDownloads: boolean;
  setMobileDownloads: Dispatch<SetStateAction<boolean>>;
}

/** Downloads settings — cache size, retention, mobile downloads. */
export function DownloadsTab({ cacheLimit, setCacheLimit, keepDays, setKeepDays, mobileDownloads, setMobileDownloads }: DownloadsTabProps) {
  return (
    <>
      <SettingsRow label={strings.settings.cacheLimit}>
        <Select
          aria-label={strings.settings.cacheLimit}
          value={cacheLimit}
          onChange={(event) => setCacheLimit(event.target.value)}
          options={["10", "20", "50", "100"].map((gb) => ({ value: gb, label: strings.admin.gigabytes(Number(gb)) }))}
        />
      </SettingsRow>
      <SettingsRow label={strings.settings.keepDownloads}>
        <Select
          aria-label={strings.settings.keepDownloads}
          value={keepDays}
          onChange={(event) => setKeepDays(event.target.value)}
          options={["7", "30", "90"].map((days) => ({ value: days, label: strings.settings.days(Number(days)) }))}
        />
      </SettingsRow>
      <SettingsRow label={strings.settings.allowMobileDownloads}>
        <Switch checked={mobileDownloads} onCheckedChange={setMobileDownloads} label={strings.settings.allowMobileDownloads} />
      </SettingsRow>
    </>
  );
}
