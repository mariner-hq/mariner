import { useState } from "react";
import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Button } from "@/components/ui/Button";
import { ErrorState } from "@/components/ui/ErrorState";
import { LoadingState } from "@/components/ui/LoadingState";
import { Tabs, type TabItem } from "@/components/ui/Tabs";
import { useSettings } from "@/hooks/use-settings";
import { strings } from "@/lib/strings";
import { BandwidthTab } from "@/pages/admin/settings/BandwidthTab";
import { DownloadsTab } from "@/pages/admin/settings/DownloadsTab";
import { EventsTab } from "@/pages/admin/settings/EventsTab";
import { GeneralTab } from "@/pages/admin/settings/GeneralTab";
import { LoggingTab } from "@/pages/admin/settings/LoggingTab";
import { PlaybackTab } from "@/pages/admin/settings/PlaybackTab";
import { PowerTab } from "@/pages/admin/settings/PowerTab";
import { SessionTab } from "@/pages/admin/settings/SessionTab";

type TabId = "general" | "session" | "logging" | "downloads" | "playback" | "events" | "bandwidth-power";

/** Bandwidth (MAR-073) and Power (MAR-062) share one deferred tab. */
const BANDWIDTH_POWER_LABEL = `${strings.settings.bandwidth} / ${strings.settings.power}`;

const TABS: readonly TabItem<TabId>[] = [
  { id: "general", label: strings.settings.general },
  { id: "session", label: strings.settings.settings.session },
  { id: "logging", label: strings.settings.settings.logging },
  { id: "downloads", label: strings.settings.downloads },
  { id: "playback", label: strings.settings.playback },
  { id: "events", label: strings.settings.settings.events },
  { id: "bandwidth-power", label: BANDWIDTH_POWER_LABEL },
];

/** Settings hub — one card per editable setting, grouped by section. */
export function SettingsPage() {
  const [tab, setTab] = useState<TabId>("general");
  const { data, isPending, isError, refetch } = useSettings();

  return (
    <AdminPageLayout title={strings.settings.title} body={strings.settings.body}>
      {isPending ? (
        <LoadingState label={strings.common.loading} />
      ) : isError ? (
        <ErrorState
          title={strings.error.generic}
          action={
            <Button variant="outline" onClick={() => void refetch()}>
              {strings.error.retry}
            </Button>
          }
        />
      ) : (
        <>
          <Tabs tabs={TABS} value={tab} onValueChange={setTab} />
          <div className="mt-6 max-w-2xl space-y-4">
            {tab === "general" && <GeneralTab editable={data.editable} readOnly={data.read_only} />}
            {tab === "session" && <SessionTab settings={data.editable} />}
            {tab === "logging" && <LoggingTab settings={data.editable} />}
            {tab === "downloads" && <DownloadsTab settings={data.editable} />}
            {tab === "playback" && <PlaybackTab settings={data.editable} />}
            {tab === "events" && <EventsTab settings={data.editable} />}
            {tab === "bandwidth-power" && (
              <div className="grid gap-4 lg:grid-cols-2">
                <BandwidthTab />
                <PowerTab />
              </div>
            )}
          </div>
        </>
      )}
    </AdminPageLayout>
  );
}
