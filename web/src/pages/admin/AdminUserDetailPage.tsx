import { useState } from "react";
import { useParams } from "@tanstack/react-router";
import { AdminNav } from "@/components/admin/AdminNav";
import { usePendingRequestCount } from "@/features/requests/hooks/use-admin-requests";
import { Avatar } from "@/components/ui/Avatar";
import { Button } from "@/components/ui/Button";
import { ErrorState } from "@/components/ui/ErrorState";
import { PageSkeleton } from "@/components/ui/PageSkeleton";
import { Tabs, type TabItem } from "@/components/ui/Tabs";
import { useAdminUser } from "@/hooks/use-admin-users";
import { strings } from "@/lib/strings";
import { AccessTab } from "@/pages/admin/user-detail/AccessTab";
import { ParentalTab } from "@/pages/admin/user-detail/ParentalTab";
import { ScreenTimeTab } from "@/pages/admin/user-detail/ScreenTimeTab";
import { StatsTab } from "@/pages/admin/user-detail/StatsTab";
import { avatarUrl } from "@/features/profile/lib/avatar-art";
import { asPersonaKind } from "@/features/personas/lib/persona";

type TabId = "parental" | "access" | "screen-time" | "stats";

/** Edit user — parental controls, library access, screen time, stats. */
export function AdminUserDetailPage() {
  const { id } = useParams({ from: "/auth-guard/shell/admin/users/$id" });
  // Keyed by id: the route is reused across users, so the tabs' form state
  // must reset when the target changes (browser back/forward, edit → edit).
  return <UserDetail key={id} id={id} />;
}

function UserDetail({ id }: { id: string }) {
  const { data: pendingRequests = 0 } = usePendingRequestCount();
  const { data: user, isPending, isError, refetch } = useAdminUser(id);
  const [tab, setTab] = useState<TabId>("parental");

  if (isPending) {
    // No header is known yet (the user row is in flight) — the skeleton
    // includes a title block so the page still reads as a page.
    return <PageSkeleton shape="form" showTitle />;
  }

  if (isError) {
    return (
      <ErrorState
        title={strings.error.generic}
        action={
          <Button variant="outline" onClick={() => void refetch()}>
            {strings.error.retry}
          </Button>
        }
      />
    );
  }

  // Typed so `onValueChange` narrows to TabId — no cast at the call site.
  const tabs: TabItem<TabId>[] = [
    { id: "parental", label: strings.admin.users.parental },
    { id: "access", label: strings.admin.users.libraryAccess },
    { id: "screen-time", label: strings.admin.users.screenTime },
    { id: "stats", label: strings.admin.users.watchStats },
  ];

  const persona = asPersonaKind(user.profile.kind);

  return (
    <div className="py-4">
      <div className="mb-8 flex flex-wrap items-center gap-4 border-b border-outline-variant/30 pb-4">
        <Avatar
          name={user.display_name ?? user.username}
          src={avatarUrl(user.profile.avatar_key)}
          size="lg"
        />
        <div>
          <h1 className="text-headline-lg font-headline-lg text-on-surface">{user.display_name ?? user.username}</h1>
          <p className="text-body-md text-on-surface-variant">
            {strings.shell.atUsername(user.username)} · {strings.profile.kinds[persona]}
          </p>
        </div>
      </div>
      <AdminNav className="lg:hidden" pendingRequests={pendingRequests} />
      <Tabs tabs={tabs} value={tab} onValueChange={setTab} />

      {/* Content spans the same width as the tab bar — no narrow column. */}
      <div className="mt-6 space-y-8">
        {tab === "parental" && <ParentalTab userId={id} user={user} />}
        {tab === "access" && <AccessTab userId={id} user={user} />}
        {tab === "screen-time" && <ScreenTimeTab />}
        {tab === "stats" && <StatsTab userId={id} />}
      </div>
    </div>
  );
}
