import { useEffect, useState, type FormEvent } from "react";
import { Outlet, useNavigate } from "@tanstack/react-router";
import { ShellBottomNav } from "@/components/shell/shell-bottom-nav";
import { ShellRail } from "@/components/shell/shell-rail";
import { ShellTopBar } from "@/components/shell/shell-top-bar";
import { useActivityFeed } from "@/hooks/use-activity";
import { useCurrentUser, useLogout } from "@/hooks/use-auth";
import { strings } from "@/lib/strings";

/** App shell — top bar + left rail + mobile bottom nav (§11). */
export function AppShell() {
  const navigate = useNavigate();
  const { data: user } = useCurrentUser();
  const logout = useLogout();
  const { data: feed } = useActivityFeed();
  const [query, setQuery] = useState("");
  const [activity, setActivity] = useState(() => feed.slice(0, 3));
  const [easyReading, setEasyReading] = useState(false);

  // Grandparent / easy-reading mode: scales all rem text globally (16).
  useEffect(() => {
    document.documentElement.dataset.reading = easyReading ? "on" : "off";
    return () => {
      delete document.documentElement.dataset.reading;
    };
  }, [easyReading]);

  const displayName = user?.display_name ?? user?.username ?? strings.shell.fallbackName;
  const isAdmin = user?.is_admin ?? false;

  function onSearch(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    const q = query.trim();
    if (q) void navigate({ to: "/search", search: { q, filter: "all" } });
  }

  function onSignOut() {
    logout.mutate(undefined, {
      onSuccess: () => {
        void navigate({ to: "/login" });
      },
    });
  }

  function onMarkAllRead() {
    setActivity((current) => current.map((entry) => ({ ...entry, unread: false })));
  }

  return (
    <div className="min-h-screen bg-background">
      <ShellTopBar
        query={query}
        onQueryChange={setQuery}
        onSearch={onSearch}
        activity={activity}
        onMarkAllRead={onMarkAllRead}
        onSignOut={onSignOut}
        displayName={displayName}
        username={user?.username ?? ""}
        easyReading={easyReading}
        onToggleEasyReading={() => setEasyReading((value) => !value)}
      />
      <ShellRail isAdmin={isAdmin} />
      <main className="pb-24 pt-24 lg:pl-72">
        <div className="content-main px-gutter-mobile md:px-gutter-desktop">
          <Outlet />
        </div>
      </main>
      <ShellBottomNav isAdmin={isAdmin} />
    </div>
  );
}
