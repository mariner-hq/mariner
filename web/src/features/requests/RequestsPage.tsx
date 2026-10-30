import { useState } from "react";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { Tabs } from "@/components/ui/Tabs";
import { ExploreTab } from "@/features/requests/components/ExploreTab";
import { MyRequestsTab } from "@/features/requests/components/MyRequestsTab";
import { REQUEST_TABS, type RequestTab } from "@/lib/constants";
import { strings } from "@/lib/strings";

/** The non-admin request inbox: “My requests” and “Explore” tabs. */
export function RequestsPage() {
  const { tab } = useSearch({ from: "/auth-guard/shell/requests" });
  const navigate = useNavigate();
  const [banner, setBanner] = useState<string | null>(null);

  const tabs = REQUEST_TABS.map((id) => ({
    id,
    label: id === "mine" ? strings.requests.tabs.mine : strings.requests.tabs.explore,
  }));

  function changeTab(next: RequestTab) {
    setBanner(null);
    void navigate({ to: "/requests", search: { tab: next } });
  }

  function onCreated() {
    setBanner(strings.requests.sent);
    void navigate({ to: "/requests", search: { tab: "mine" } });
  }

  return (
    <div className="mx-auto max-w-6xl py-4">
      <div className="mb-6 border-b border-outline-variant/30 pb-4">
        <h1 className="text-display-hero font-display-hero tracking-tight text-on-surface">
          {strings.requests.title}
        </h1>
        <p className="mt-2 text-body-md text-on-surface-variant">{strings.requests.body}</p>
      </div>

      <Tabs
        tabs={tabs}
        value={tab}
        onValueChange={changeTab}
        className="mb-5"
      />

      {banner && (
        <p
          role="status"
          className="mb-4 rounded-lg border border-accent-sea-glass/30 bg-accent-sea-glass/10 px-4 py-3 text-sm text-on-surface"
        >
          {banner}
        </p>
      )}

      {tab === "mine" ? (
        <MyRequestsTab onExplore={() => changeTab("explore")} />
      ) : (
        <ExploreTab onCreated={onCreated} />
      )}
    </div>
  );
}
