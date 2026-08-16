import { AdminPageLayout } from "@/components/admin/AdminPageLayout";
import { Button } from "@/components/ui/Button";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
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
import type { ReactNode } from "react";

/** Bandwidth (MAR-073) and Power (MAR-062) share one deferred section. */
const BANDWIDTH_POWER_LABEL = `${strings.settings.bandwidth} / ${strings.settings.power}`;

/** One settings section — heading plus its cards. The admin tab bar is the
 *  only navigation here: sections stack on one page instead of a second tab
 *  row nested under the admin tabs. */
function SettingsSection({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section aria-label={title} className="space-y-4">
      <h2 className="text-headline-md font-headline-md text-on-surface">{title}</h2>
      {children}
    </section>
  );
}

/** Settings hub — one card per editable setting, grouped by section. */
export function SettingsPage() {
  const { data, isPending, isError, refetch } = useSettings();

  return (
    <AdminPageLayout title={strings.settings.title} body={strings.settings.body}>
      {isPending ? (
        <PageSkeleton shape="settings" />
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
        <div className="max-w-2xl space-y-8">
          <SettingsSection title={strings.settings.general}>
            <GeneralTab editable={data.editable} readOnly={data.read_only} />
          </SettingsSection>
          <SettingsSection title={strings.settings.settings.session}>
            <SessionTab settings={data.editable} />
          </SettingsSection>
          <SettingsSection title={strings.settings.settings.logging}>
            <LoggingTab settings={data.editable} />
          </SettingsSection>
          <SettingsSection title={strings.settings.downloads}>
            <DownloadsTab settings={data.editable} />
          </SettingsSection>
          <SettingsSection title={strings.settings.playback}>
            <PlaybackTab settings={data.editable} />
          </SettingsSection>
          <SettingsSection title={strings.settings.settings.events}>
            <EventsTab settings={data.editable} />
          </SettingsSection>
          <SettingsSection title={BANDWIDTH_POWER_LABEL}>
            <div className="grid gap-4 lg:grid-cols-2">
              <BandwidthTab />
              <PowerTab />
            </div>
          </SettingsSection>
        </div>
      )}
    </AdminPageLayout>
  );
}
