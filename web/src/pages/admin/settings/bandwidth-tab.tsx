import type { Dispatch, SetStateAction } from "react";
import { Select } from "@/components/ui/select";
import { strings } from "@/lib/strings";
import { SettingsRow } from "@/pages/admin/settings/settings-row";

export interface BandwidthTabProps {
  capPerStream: string;
  setCapPerStream: Dispatch<SetStateAction<string>>;
  capTotal: string;
  setCapTotal: Dispatch<SetStateAction<string>>;
}

/** Bandwidth settings — per-stream and total caps. */
export function BandwidthTab({ capPerStream, setCapPerStream, capTotal, setCapTotal }: BandwidthTabProps) {
  return (
    <>
      <SettingsRow label={strings.settings.capPerStream}>
        <Select
          aria-label={strings.settings.capPerStream}
          value={capPerStream}
          onChange={(event) => setCapPerStream(event.target.value)}
          options={[4, 8, 12, 20].map((mbps) => ({ value: String(mbps), label: strings.settings.mbps(mbps) }))}
        />
      </SettingsRow>
      <SettingsRow label={strings.settings.capTotal}>
        <Select
          aria-label={strings.settings.capTotal}
          value={capTotal}
          onChange={(event) => setCapTotal(event.target.value)}
          options={[
            { value: "unlimited", label: strings.settings.unlimited },
            ...[20, 50, 100].map((mbps) => ({ value: String(mbps), label: strings.settings.mbps(mbps) })),
          ]}
        />
      </SettingsRow>
    </>
  );
}
