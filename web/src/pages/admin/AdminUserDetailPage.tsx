import { useEffect, useState } from "react";
import { useParams } from "@tanstack/react-router";
import { Check } from "lucide-react";
import { AdminNav } from "@/components/admin/admin-nav";
import { Avatar } from "@/components/ui/avatar";
import { Button } from "@/components/ui/button";
import { Tabs, type TabItem } from "@/components/ui/tabs";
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
  // Keyed by id: the route is reused across users, so the form's local state
  // must reset when the target changes (browser back/forward, edit → edit).
  return <UserDetail key={id} id={id} />;
}

function UserDetail({ id }: { id: string }) {
  const { data: user } = useAdminUser(id);
  const { data: settings } = useUserSettings(id);
  const { data: libraries } = useAdminLibraries();
  const [tab, setTab] = useState<TabId>("parental");
  const [saved, setSaved] = useState(false);

  const [maxRating, setMaxRating] = useState(settings?.maxContentRating ?? "");
  const [pin, setPin] = useState(settings?.pin ?? "");
  const [libraryIds, setLibraryIds] = useState(settings?.libraryIds ?? []);
  const [screenEnabled, setScreenEnabled] = useState(settings?.screenTimeEnabled ?? false);
  const [dailyLimit, setDailyLimit] = useState(settings?.dailyLimitMinutes ?? 60);
  const [windowStart, setWindowStart] = useState(settings?.windowStart ?? "06:00");
  const [windowEnd, setWindowEnd] = useState(settings?.windowEnd ?? "22:00");

  // Effect-owned "Saved" flash — cleared on unmount and when it flips back.
  useEffect(() => {
    if (!saved) return;
    const timeout = window.setTimeout(() => setSaved(false), 1_600);
    return () => window.clearTimeout(timeout);
  }, [saved]);

  if (!user || !settings) {
    return <div className="py-16 text-center text-on-surface-variant">{strings.auth.loading}</div>;
  }

  // Typed so `onValueChange` narrows to TabId — no cast at the call site.
  const tabs: TabItem<TabId>[] = [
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
          <p className="text-body-md text-on-surface-variant">{strings.shell.atUsername(user.username)}</p>
        </div>
        <div className="ml-auto flex items-center gap-3">
          {saved && (
            <span role="status" aria-live="polite" className="flex items-center gap-1.5 text-sm text-accent-sea-glass">
              <Check className="h-4 w-4" aria-hidden="true" />
              {strings.admin.users.saved}
            </span>
          )}
          <Button variant="accent" onClick={() => setSaved(true)}>
            {strings.admin.users.save}
          </Button>
        </div>
      </div>
      <AdminNav />
      <Tabs tabs={tabs} value={tab} onValueChange={setTab} />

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
