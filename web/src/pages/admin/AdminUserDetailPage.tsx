import { useState } from "react";
import { useParams } from "@tanstack/react-router";
import { Check } from "lucide-react";
import { AdminNav } from "@/components/admin/admin-nav";
import { Avatar } from "@/components/ui/avatar";
import { Button } from "@/components/ui/button";
import { Tabs } from "@/components/ui/tabs";
import { useAdminUser, useUserSettings } from "@/hooks/use-admin-users";
import { useAdminLibraries } from "@/hooks/use-admin-libraries";
import { strings } from "@/lib/strings";
import { AccessTab } from "@/pages/admin/user-detail/access-tab";
import { ParentalTab } from "@/pages/admin/user-detail/parental-tab";
import { ScreenTimeTab } from "@/pages/admin/user-detail/screen-time-tab";
import { StatsTab } from "@/pages/admin/user-detail/stats-tab";

type TabId = "parental" | "access" | "screen-time" | "stats";

/** Edit user — parental controls, library access, screen time, stats (10). */
export function AdminUserDetailPage() {
  const { id } = useParams({ from: "/auth-guard/shell/admin/users/$id" });
  const { data: user } = useAdminUser(id);
  const { data: settings } = useUserSettings(id);
  const { data: libraries } = useAdminLibraries();
  const [tab, setTab] = useState<TabId>("parental");

  const [maxRating, setMaxRating] = useState(settings?.maxContentRating ?? "");
  const [pin, setPin] = useState(settings?.pin ?? "");
  const [libraryIds, setLibraryIds] = useState(settings?.libraryIds ?? []);
  const [screenEnabled, setScreenEnabled] = useState(settings?.screenTimeEnabled ?? false);
  const [dailyLimit, setDailyLimit] = useState(settings?.dailyLimitMinutes ?? 60);
  const [windowStart, setWindowStart] = useState(settings?.windowStart ?? "06:00");
  const [windowEnd, setWindowEnd] = useState(settings?.windowEnd ?? "22:00");
  const [saved, setSaved] = useState(false);

  if (!user || !settings) {
    return null;
  }

  function save() {
    setSaved(true);
    window.setTimeout(() => setSaved(false), 1_600);
  }

  const tabs = [
    { id: "parental", label: strings.admin.users.parental },
    { id: "access", label: strings.admin.users.libraryAccess },
    { id: "screen-time", label: strings.admin.users.screenTime },
    { id: "stats", label: strings.admin.users.watchStats },
  ];

  return (
    <div className="py-4">
      <div className="mb-8 flex flex-wrap items-center gap-4 border-b border-outline-variant/30 pb-4">
        <Avatar name={user.display_name ?? user.username} size="lg" />
        <div>
          <h1 className="text-headline-lg font-headline-lg text-on-surface">{user.display_name ?? user.username}</h1>
          <p className="text-body-md text-on-surface-variant">@{user.username}</p>
        </div>
        <div className="ml-auto flex items-center gap-3">
          {saved && (
            <span role="status" aria-live="polite" className="flex items-center gap-1.5 text-sm text-accent-sea-glass">
              <Check className="h-4 w-4" aria-hidden="true" />
              {strings.admin.users.saved}
            </span>
          )}
          <Button variant="accent" onClick={save}>
            {strings.admin.users.save}
          </Button>
        </div>
      </div>
      <AdminNav />
      <Tabs tabs={tabs} value={tab} onValueChange={(value) => setTab(value as TabId)} />

      <div className="mt-6 max-w-2xl space-y-8">
        {tab === "parental" && <ParentalTab maxRating={maxRating} setMaxRating={setMaxRating} pin={pin} setPin={setPin} />}
        {tab === "access" && <AccessTab libraryIds={libraryIds} setLibraryIds={setLibraryIds} libraries={libraries} />}
        {tab === "screen-time" && (
          <ScreenTimeTab
            screenEnabled={screenEnabled}
            setScreenEnabled={setScreenEnabled}
            dailyLimit={dailyLimit}
            setDailyLimit={setDailyLimit}
            windowStart={windowStart}
            setWindowStart={setWindowStart}
            windowEnd={windowEnd}
            setWindowEnd={setWindowEnd}
          />
        )}
        {tab === "stats" && <StatsTab stats={settings.stats} />}
      </div>
    </div>
  );
}
