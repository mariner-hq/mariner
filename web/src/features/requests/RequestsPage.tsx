import { useState } from "react";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { Tabs } from "@/components/ui/Tabs";
import { ExploreTab } from "@/features/requests/components/ExploreTab";
import { MyRequestsTab } from "@/features/requests/components/MyRequestsTab";
import {
  REQUEST_TABS,
  type RequestMediaTypeFilter,
  type RequestTab,
} from "@/lib/constants";
import { strings } from "@/lib/strings";

/** URL-owned patch for the request page state. */
interface RequestsSearchPatch {
  tab?: RequestTab;
  q?: string;
  type?: RequestMediaTypeFilter;
  page?: number;
}

/** The non-admin request inbox: “My requests” and “Explore” tabs. */
export function RequestsPage() {
  const { tab, q, type, page } = useSearch({ from: "/auth-guard/shell/requests" });
  const navigate = useNavigate();
  const [banner, setBanner] = useState<string | null>(null);

  const mediaType = type ?? "all";
  const submittedQuery = q ?? "";
  const pageIndex = Math.max(0, (page ?? 1) - 1);

  const tabs = REQUEST_TABS.map((id) => ({
    id,
    label: id === "mine" ? strings.requests.tabs.mine : strings.requests.tabs.explore,
  }));

  function updateSearch(patch: RequestsSearchPatch) {
    void navigate({
      to: "/requests",
      search: {
        tab: patch.tab ?? tab,
        q: "q" in patch ? patch.q : q,
        type: "type" in patch ? patch.type : type,
        page: "page" in patch ? patch.page : page,
      },
    });
  }

  function changeTab(next: RequestTab) {
    setBanner(null);
    updateSearch({ tab: next, page: undefined });
  }

  function changePage(next: number) {
    updateSearch({ page: next + 1 === 1 ? undefined : next + 1 });
  }

  function onCreated() {
    setBanner(strings.requests.sent);
    updateSearch({ tab: "mine", page: undefined });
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
        <MyRequestsTab
          page={pageIndex}
          onPageChange={changePage}
          onExplore={() => changeTab("explore")}
        />
      ) : (
        <ExploreTab
          mediaType={mediaType}
          submittedQuery={submittedQuery}
          page={pageIndex}
          onMediaTypeChange={(next) =>
            updateSearch({ type: next, q: undefined, page: undefined })
          }
          onSubmit={(query) => updateSearch({ q: query, page: undefined })}
          onClear={() => updateSearch({ q: undefined, page: undefined })}
          onPageChange={changePage}
          onCreated={onCreated}
        />
      )}
    </div>
  );
}
