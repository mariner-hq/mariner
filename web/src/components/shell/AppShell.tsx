import { useCallback, useEffect, useMemo } from "react";
import { Suspense } from "react";
import { Outlet, useNavigate } from "@tanstack/react-router";
import { ShellBottomNav } from "@/components/shell/ShellBottomNav";
import { ShellTopBar } from "@/components/shell/ShellTopBar";
import { RouteFallback } from "@/components/ui/RouteFallback";
import { PosterHoverProvider } from "@/components/media/PosterHoverProvider";
import { useActivityEntries } from "@/hooks/use-activity";
import { useCurrentUser, useLogout } from "@/hooks/use-auth";
import { useRailCollapsed } from "@/hooks/use-rail-collapsed";
import { usePartyPresenceSync } from "@/features/party/hooks/use-party-presence";
import { useCurrentProfile } from "@/features/profile/hooks/use-profile";
import { useEasyReading } from "@/features/profile/hooks/use-easy-reading";
import { asPersonaKind } from "@/features/personas/lib/persona";
import { PersonaShell } from "@/features/personas/PersonaShell";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/** App shell — glass top bar + full-height collapsible left rail + mobile
 *  bottom nav. The rail-dock collapse state lives here: the rail width, the
 *  top bar offset, and the content column's left padding all derive from it
 *  and must animate in sync (§11). The profile's persona picks the navigation
 *  shell and the [data-persona] token overrides (MAR-155). */
export function AppShell() {
  const navigate = useNavigate();
  const { data: user } = useCurrentUser();
  const profile = useCurrentProfile();
  const logout = useLogout();
  // Party presence events (MAR-049): near-instant discovery/removal of rooms
  // on the nav indicator and item-page join affordance for non-members — the
  // global SSE feed is mounted with the shell so every shell page observes it.
  usePartyPresenceSync();
  // Read state lives in the query cache (useActivityEntries), so the bell and
  // the activity page share one "mark all read" source.
  const { entries: feed, markAllRead } = useActivityEntries();
  const easyReading = useEasyReading();
  const [railCollapsed, toggleRail] = useRailCollapsed();

  const persona = asPersonaKind(profile?.kind);
  // Persona rails are always expanded — the dock toggle is a standard-only
  // affordance, so the content padding must not follow `railCollapsed` there.
  const effectiveCollapsed = persona === "standard" ? railCollapsed : false;
  // Grandparent mode forces the larger type/contrast treatment on.
  const readingOn = easyReading.enabled || persona === "grandparent";

  // Grandparent / easy-reading mode: scales all rem text globally (16).
  useEffect(() => {
    document.documentElement.dataset.reading = readingOn ? "on" : "off";
    return () => {
      delete document.documentElement.dataset.reading;
    };
  }, [readingOn]);

  // Command palette shortcut: Cmd/Ctrl+K opens the search overlay from
  // anywhere in the shell (the palette itself closes on Escape).
  useEffect(() => {
    function onKeyDown(event: KeyboardEvent) {
      if (!(event.metaKey || event.ctrlKey) || event.key.toLowerCase() !== "k") return;
      event.preventDefault();
      if (window.location.pathname === "/search") return;
      void navigate({ to: "/search", search: { q: "", filter: "all" } });
    }
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [navigate]);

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

  const onOpenProfile = useCallback(() => {
    void navigate({ to: "/profile" });
  }, [navigate]);

  const toggleEasyReading = easyReading.toggle;
  const onToggleEasyReading = useCallback(() => toggleEasyReading(), [toggleEasyReading]);

  // Stable slice so the memoized top bar doesn't re-render when the shell does.
  const activity = useMemo(() => feed.slice(0, 3), [feed]);

  return (
    <PosterHoverProvider>
      <div data-persona={persona} className="min-h-screen">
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
          onOpenProfile={onOpenProfile}
          displayName={displayName}
          username={user?.username ?? ""}
          easyReading={easyReading.enabled}
          onToggleEasyReading={onToggleEasyReading}
          isAdmin={isAdmin}
          railCollapsed={railCollapsed}
          onToggleRail={toggleRail}
        />
        <PersonaShell kind={persona} isAdmin={isAdmin} collapsed={railCollapsed} />
        <main
          id="main-content"
          className={cn(
            "pb-24 pt-24 transition-padding duration-300 ease-out",
            effectiveCollapsed ? "lg:pl-28" : "lg:pl-72",
          )}
        >
          <div className="content-main px-gutter-mobile md:px-gutter-desktop">
            {/* Inner Suspense for lazy SHELL pages (party lobby, …): the root
                boundary would replace the WHOLE app (chrome included) with the
                fallback while a chunk loads — a full-screen flash on every
                navigation into a lazy page. Here the top bar/rail stay put and
                only the content column shows the skeleton (MAR-049). */}
            <Suspense fallback={<RouteFallback />}>
              <Outlet />
            </Suspense>
          </div>
        </main>
        <ShellBottomNav isAdmin={isAdmin} />
      </div>
    </PosterHoverProvider>
  );
}
