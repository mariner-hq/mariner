import { useCallback, useEffect, useMemo, useState } from "react";
import { Outlet, useNavigate } from "@tanstack/react-router";
import { ShellBottomNav } from "@/components/shell/ShellBottomNav";
import { ShellRail } from "@/components/shell/ShellRail";
import { ShellTopBar } from "@/components/shell/ShellTopBar";
import { PosterHoverProvider } from "@/components/media/PosterHoverProvider";
import { useActivityEntries } from "@/hooks/use-activity";
import { useCurrentUser, useLogout } from "@/hooks/use-auth";
import { useRailCollapsed } from "@/hooks/use-rail-collapsed";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/** App shell — glass top bar + full-height collapsible left rail + mobile
 *  bottom nav. The rail-dock collapse state lives here: the rail width, the
 *  top bar offset, and the content column's left padding all derive from it
 *  and must animate in sync (§11). */
export function AppShell() {
  const navigate = useNavigate();
  const { data: user } = useCurrentUser();
  const logout = useLogout();
  // Read state lives in the query cache (useActivityEntries), so the bell and
  // the activity page share one "mark all read" source.
  const { entries: feed, markAllRead } = useActivityEntries();
  const [easyReading, setEasyReading] = useState(false);
  const [railCollapsed, toggleRail] = useRailCollapsed();

  // Grandparent / easy-reading mode: scales all rem text globally (16).
  useEffect(() => {
    document.documentElement.dataset.reading = easyReading ? "on" : "off";
    return () => {
      delete document.documentElement.dataset.reading;
    };
  }, [easyReading]);

  const displayName = user?.display_name ?? user?.username ?? strings.shell.fallbackName;
  const isAdmin = user?.is_admin ?? false;

  const onSearch = useCallback(
    (query: string) => {
      const q = query.trim();
      if (q) void navigate({ to: "/search", search: { q, filter: "all" } });
    },
    [navigate],
  );

  const onSignOut = useCallback(() => {
    logout.mutate(undefined, {
      onSuccess: () => {
        void navigate({ to: "/login" });
      },
    });
  }, [logout, navigate]);

  const onMarkAllRead = useCallback(() => markAllRead(), [markAllRead]);

  const onToggleEasyReading = useCallback(() => setEasyReading((value) => !value), []);

  // Stable slice so the memoized top bar doesn't re-render when the shell does.
  const activity = useMemo(() => feed.slice(0, 3), [feed]);

  return (
    <PosterHoverProvider>
      <div className="min-h-screen">
        <a
          href="#main-content"
          className="sr-only z-50 rounded-md bg-surface-container-high px-4 py-2 text-sm text-on-surface focus:not-sr-only focus:fixed focus:left-4 focus:top-4"
        >
          {strings.common.skipToContent}
        </a>
        <ShellTopBar
          onSearch={onSearch}
          activity={activity}
          onMarkAllRead={onMarkAllRead}
          onSignOut={onSignOut}
          displayName={displayName}
          username={user?.username ?? ""}
          easyReading={easyReading}
          onToggleEasyReading={onToggleEasyReading}
          railCollapsed={railCollapsed}
          onToggleRail={toggleRail}
        />
        <ShellRail isAdmin={isAdmin} collapsed={railCollapsed} />
        <main
          id="main-content"
          className={cn(
            "pb-24 pt-24 transition-padding duration-300 ease-out",
            railCollapsed ? "lg:pl-28" : "lg:pl-72",
          )}
        >
          <div className="content-main px-gutter-mobile md:px-gutter-desktop">
            <Outlet />
          </div>
        </main>
        <ShellBottomNav isAdmin={isAdmin} />
      </div>
    </PosterHoverProvider>
  );
}
