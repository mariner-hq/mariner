import { useEffect, useState } from "react";
import { Check } from "lucide-react";
import { AdminPageLayout } from "@/components/admin/admin-page-layout";
import { Button } from "@/components/ui/button";
import { Tabs, type TabItem } from "@/components/ui/tabs";
import { strings } from "@/lib/strings";
import { BandwidthTab } from "@/pages/admin/settings/bandwidth-tab";
import { DownloadsTab } from "@/pages/admin/settings/downloads-tab";
import { GeneralTab } from "@/pages/admin/settings/general-tab";
import { PlaybackTab } from "@/pages/admin/settings/playback-tab";
import { PowerTab } from "@/pages/admin/settings/power-tab";

type TabId = "general" | "playback" | "downloads" | "bandwidth" | "power";

/** Settings hub — General / Playback / Downloads / Bandwidth / Power (12). */
export function SettingsPage() {
  const [tab, setTab] = useState<TabId>("general");
  const [saved, setSaved] = useState(false);

  const [serverName, setServerName] = useState<string>(strings.brand.name);
  const [scanOnBoot, setScanOnBoot] = useState(true);
  const [autoplayNext, setAutoplayNext] = useState(true);
  const [autoplayTrailers, setAutoplayTrailers] = useState(false);
  const [defaultQuality, setDefaultQuality] = useState("q-auto");
  const [allowTranscode, setAllowTranscode] = useState(true);
  const [cacheLimit, setCacheLimit] = useState("20");
  const [keepDays, setKeepDays] = useState("30");
  const [mobileDownloads, setMobileDownloads] = useState(true);
  const [capPerStream, setCapPerStream] = useState("8");
  const [capTotal, setCapTotal] = useState("unlimited");
  const [powerSave, setPowerSave] = useState(false);
  const [offHours, setOffHours] = useState(false);

  // Effect-owned "Saved" flash — cleared on unmount and when it flips back.
  useEffect(() => {
    if (!saved) return;
    const timeout = window.setTimeout(() => setSaved(false), 1_600);
    return () => window.clearTimeout(timeout);
  }, [saved]);

  function save() {
    setSaved(true);
  }

  const tabs: TabItem<TabId>[] = [
    { id: "general", label: strings.settings.general },
    { id: "playback", label: strings.settings.playback },
    { id: "downloads", label: strings.settings.downloads },
    { id: "bandwidth", label: strings.settings.bandwidth },
    { id: "power", label: strings.settings.power },
  ];

  return (
    <AdminPageLayout
      title={strings.settings.title}
      body={strings.settings.body}
      actions={
        <div className="flex items-center gap-3">
          {saved && (
            <span role="status" aria-live="polite" className="flex items-center gap-1.5 text-sm text-accent-sea-glass">
              <Check className="h-4 w-4" aria-hidden="true" />
              {strings.settings.saved}
            </span>
          )}
          <Button variant="accent" onClick={save}>
            {strings.settings.save}
          </Button>
        </div>
      }
    >
      <Tabs tabs={tabs} value={tab} onValueChange={setTab} />

      <div className="mt-6 max-w-2xl space-y-4">
        {tab === "general" && <GeneralTab serverName={serverName} setServerName={setServerName} scanOnBoot={scanOnBoot} setScanOnBoot={setScanOnBoot} />}
        {tab === "playback" && (
          <PlaybackTab
            autoplayNext={autoplayNext}
            setAutoplayNext={setAutoplayNext}
            autoplayTrailers={autoplayTrailers}
            setAutoplayTrailers={setAutoplayTrailers}
            defaultQuality={defaultQuality}
            setDefaultQuality={setDefaultQuality}
            allowTranscode={allowTranscode}
            setAllowTranscode={setAllowTranscode}
          />
        )}
        {tab === "downloads" && (
          <DownloadsTab cacheLimit={cacheLimit} setCacheLimit={setCacheLimit} keepDays={keepDays} setKeepDays={setKeepDays} mobileDownloads={mobileDownloads} setMobileDownloads={setMobileDownloads} />
        )}
        {tab === "bandwidth" && <BandwidthTab capPerStream={capPerStream} setCapPerStream={setCapPerStream} capTotal={capTotal} setCapTotal={setCapTotal} />}
        {tab === "power" && <PowerTab powerSave={powerSave} setPowerSave={setPowerSave} offHours={offHours} setOffHours={setOffHours} />}
      </div>
    </AdminPageLayout>
  );
}
