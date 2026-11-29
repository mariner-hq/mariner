import { useCallback, useEffect, useLayoutEffect, useMemo } from "react";
import { Suspense } from "react";
import { Outlet, useNavigate } from "@tanstack/react-router";
import { ShellBottomNav } from "@/components/shell/ShellBottomNav";
import { BOTTOM_NAV, navFor } from "@/components/shell/ShellNav";
import { ShellNavStrip } from "@/components/shell/ShellNavStrip";
import { ShellRail } from "@/components/shell/ShellRail";
import { ShellTopBar } from "@/components/shell/ShellTopBar";
import { RouteFallback } from "@/components/ui/RouteFallback";
import { PosterHoverProvider } from "@/components/media/PosterHoverProvider";
import { useActivityEntries } from "@/hooks/use-activity";
import { useCurrentUser, useLogout } from "@/hooks/use-auth";
import { useRailCollapsed } from "@/hooks/use-rail-collapsed";
import { usePartyPresenceSync } from "@/features/party/hooks/use-party-presence";
import { useCurrentProfile } from "@/features/profile/hooks/use-profile";
import { useResetPreference } from "@/features/profile/hooks/use-preferences";
import { useEasyReading, EasyReadingProvider } from "@/features/profile/hooks/use-easy-reading";
import { avatarUrl } from "@/features/profile/lib/avatar-art";
import { useTheme } from "@/features/theming/hooks/use-theme";
import { assignDocument } from "@/lib/navigation";
import { TOUR_COMPLETION_KEY } from "@/lib/onboarding";
import { strings } from "@/lib/strings";

/** App shell — glass top bar + full-height collapsible left rail + mobile
 *  bottom nav. Owns the Easy Reading provider so the shell toggle and the
 *  profile page share one value. */
export function AppShell() {
  return (
    <EasyReadingProvider>
      <AppShellChrome />
    </EasyReadingProvider>
  );
}

function AppShellChrome() {
  const navigate = useNavigate();
  const { data: user } = useCurrentUser();
  const profile = useCurrentProfile();
  const logout = useLogout();
  // Party presence events: near-instant discovery/removal of rooms
  // on the nav indicator and item-page join affordance for non-members — the
  // global SSE feed is mounted with the shell so every shell page observes it.
  usePartyPresenceSync();
  // Read state lives in the query cache (useActivityEntries), so the bell and
  // the activity page share one "mark all read" source.
  const { entries: feed, markAllRead } = useActivityEntries();
  const easyReading = useEasyReading();
  const [railCollapsed, toggleRail] = useRailCollapsed();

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

  // The account capsule reflects the viewer profile (name + avatar), so a
  // profile-page edit shows up immediately.
  const displayName =
    profile?.display_name ?? user?.display_name ?? user?.username ?? strings.shell.fallbackName;
  const avatarSrc = avatarUrl(profile?.avatar_key ?? null);
  const isAdmin = user?.is_admin ?? false;
  // The boot payload has already applied the theme; the provider exposes the
  // same manifest. If it has not run (tests, failed asset), fall back to the
  // persona's shell so a kid never lands in the admin-style rail.
  const theme = useTheme();
  const personaNav = profile?.kind === "kid" ? "bottom" : "rail";
  const personaNavSet = profile?.kind === "kid" ? "kid" : "full";
  const nav = theme?.layout.nav ?? personaNav;
  const navSet = theme?.layout.navSet ?? personaNavSet;

  // The boot payload owns `data-nav` (the active theme's layout role); the
  // shell only owns the user's collapse preference. Keep the attribute in
  // sync with the resolved fallback too.
  useLayoutEffect(() => {
    const root = document.documentElement;
    root.dataset.nav = nav;
    root.dataset.navCollapsed = String(railCollapsed);
    return () => {
      delete root.dataset.navCollapsed;
    };
  }, [nav, railCollapsed]);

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
        // Full load: the boot payload must resolve the anonymous theme.
        assignDocument("/login");
      },
    });
  }, [logout]);

  const onMarkAllRead = useCallback(() => markAllRead(), [markAllRead]);

  const onOpenProfile = useCallback(() => {
    void navigate({ to: "/profile" });
  }, [navigate]);

  // Replay the product tour: reset the account flag, then land on home (where
  // the tour is mounted) so it runs again.
  const { mutate: resetTourPreference } = useResetPreference();
  const onReplayTour = useCallback(() => {
    resetTourPreference(TOUR_COMPLETION_KEY, {
      onSuccess: () => void navigate({ to: "/" }),
    });
  }, [resetTourPreference, navigate]);

  const toggleEasyReading = easyReading.toggle;
  const onToggleEasyReading = useCallback(() => toggleEasyReading(), [toggleEasyReading]);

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
          onOpenProfile={onOpenProfile}
          onReplayTour={onReplayTour}
          displayName={displayName}
          avatarUrl={avatarSrc}
          username={user?.username ?? ""}
          easyReading={easyReading.enabled}
          onToggleEasyReading={onToggleEasyReading}
          isAdmin={isAdmin}
          hasRail={nav === "rail"}
          railCollapsed={railCollapsed}
          onToggleRail={toggleRail}
        />
        {nav === "rail" ? (
          <ShellRail isAdmin={isAdmin} collapsed={railCollapsed} />
        ) : nav === "top" || nav === "tiles" ? (
          <ShellNavStrip variant={nav} isAdmin={isAdmin} />
        ) : null}
        <main
          id="main-content"
          className="shell-main transition-padding duration-300 ease-out"
        >
          <div className="content-main px-gutter-mobile md:px-gutter-desktop">
            {/* Inner Suspense for lazy SHELL pages (party lobby, …): the root
                boundary would replace the WHOLE app (chrome included) with the
                fallback while a chunk loads — a full-screen flash on every
                navigation into a lazy page. Here the top bar/rail stay put and
                only the content column shows the skeleton. */}
            <Suspense fallback={<RouteFallback />}>
              <Outlet />
            </Suspense>
          </div>
        </main>
        <ShellBottomNav
          isAdmin={isAdmin}
          primary={nav === "bottom"}
          items={nav === "bottom" ? navFor(navSet) : BOTTOM_NAV}
        />
      </div>
    </PosterHoverProvider>
  );
}
