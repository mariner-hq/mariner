import type { Dispatch, SetStateAction } from "react";
import { Select } from "@/components/ui/select";
import { Switch } from "@/components/ui/switch";
import { strings } from "@/lib/strings";
import { SettingsRow } from "@/pages/admin/settings/settings-row";

export interface PlaybackTabProps {
  autoplayNext: boolean;
  setAutoplayNext: Dispatch<SetStateAction<boolean>>;
  autoplayTrailers: boolean;
  setAutoplayTrailers: Dispatch<SetStateAction<boolean>>;
  defaultQuality: string;
  setDefaultQuality: Dispatch<SetStateAction<string>>;
  allowTranscode: boolean;
  setAllowTranscode: Dispatch<SetStateAction<boolean>>;
}

/** Playback settings — autoplay, default quality, transcoding. */
export function PlaybackTab({
  autoplayNext,
  setAutoplayNext,
  autoplayTrailers,
  setAutoplayTrailers,
  defaultQuality,
  setDefaultQuality,
  allowTranscode,
  setAllowTranscode,
}: PlaybackTabProps) {
  return (
    <>
      <SettingsRow label={strings.settings.autoplayNext}>
        <Switch checked={autoplayNext} onCheckedChange={setAutoplayNext} label={strings.settings.autoplayNext} />
      </SettingsRow>
      <SettingsRow label={strings.settings.autoplayTrailers}>
        <Switch checked={autoplayTrailers} onCheckedChange={setAutoplayTrailers} label={strings.settings.autoplayTrailers} />
      </SettingsRow>
      <SettingsRow label={strings.settings.defaultQuality}>
        <Select aria-label={strings.settings.defaultQuality} value={defaultQuality} onChange={(event) => setDefaultQuality(event.target.value)} options={["q-auto", "q-1080", "q-720"]} />
      </SettingsRow>
      <SettingsRow label={strings.settings.allowTranscode}>
        <Switch checked={allowTranscode} onCheckedChange={setAllowTranscode} label={strings.settings.allowTranscode} />
      </SettingsRow>
    </>
  );
}
