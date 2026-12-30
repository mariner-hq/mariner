import { useCallback, useEffect, useLayoutEffect, useMemo, useState } from "react";
import { Suspense } from "react";
import { Outlet, useLocation, useNavigate } from "@tanstack/react-router";
import { AdminSidebarNav } from "@/components/admin/AdminSidebarNav";
import { ShellBottomNav } from "@/components/shell/ShellBottomNav";
import { BOTTOM_NAV, navFor } from "@/components/shell/ShellNav";
import { ShellNavStrip } from "@/components/shell/ShellNavStrip";
import { ShellRail } from "@/components/shell/ShellRail";
import { ShellTopBar } from "@/components/shell/ShellTopBar";
import { RouteFallback } from "@/components/ui/RouteFallback";
import { Banner } from "@/components/ui/Banner";
import { Button } from "@/components/ui/Button";
import { PosterHoverProvider } from "@/components/media/PosterHoverProvider";
import { useActivityEntries } from "@/hooks/use-activity";
import { ArtSourceContext } from "@/components/ui/art-source";
import { useEnrichmentCompletion } from "@/hooks/use-health";
import { useCurrentUser, useLogout } from "@/hooks/use-auth";
import { useRailCollapsed } from "@/hooks/use-rail-collapsed";
import { usePartyPresenceSync } from "@/features/party/hooks/use-party-presence";
import { useCurrentProfile } from "@/features/profile/hooks/use-profile";
import { TourReplay } from "@/features/onboarding/WelcomeTour";
import { useEasyReading, EasyReadingProvider } from "@/features/profile/hooks/use-easy-reading";
import { avatarUrl } from "@/features/profile/lib/avatar-art";
import { useTheme } from "@/features/theming/hooks/use-theme";
import { assignDocument } from "@/lib/navigation";
import { strings } from "@/lib/strings";

/** App shell — glass top bar + collapsible left rail + mobile bottom nav.
 *  Owns the Easy Reading provider so the shell toggle and profile page share one value. */
export function AppShell() {
  const resolveArt = useEnrichmentCompletion();
  return (
    <ArtSourceContext.Provider value={resolveArt}>
      <EasyReadingProvider>
        <AppShellChrome />
      </EasyReadingProvider>
    </ArtSourceContext.Provider>
  );
}

function AppShellChrome() {
  const navigate = useNavigate();
  const { data: user } = useCurrentUser();
  const profile = useCurrentProfile();
  const logout = useLogout((outcome) => {
    // Full load: the boot payload must resolve the anonymous theme.
    assignDocument(outcome === "expired" ? "/login?reason=expired" : "/login");
  });
  // Party presence events drive room discovery/removal on the nav indicator;
  // the SSE feed is mounted here so every shell page observes it.
  usePartyPresenceSync();
  // Read state lives in the query cache (useActivityEntries), so the bell and
  // the activity page share one "mark all read" source.
  const { entries: feed, markAllRead } = useActivityEntries();
  const easyReading = useEasyReading();
  const [railCollapsed, toggleRail] = useRailCollapsed();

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

  // Profile first so a profile-page edit shows up in the account capsule immediately.
  const displayName =
    profile?.display_name ?? user?.display_name ?? user?.username ?? strings.shell.fallbackName;
  const avatarSrc = avatarUrl(profile?.avatar_key ?? null);
  const isAdmin = user?.is_admin ?? false;
  // A missing boot script must not switch the desktop shell or widen kid navigation.
  const theme = useTheme();
  const personaNavSet = profile?.kind === "kid" ? "kid" : "full";
  const nav = theme?.layout.nav ?? "top";
  const inAdmin = useLocation({ select: ({ pathname }) => pathname === "/admin" || pathname.startsWith("/admin/") });
  const showAdminNav = isAdmin && inAdmin && nav !== "rail";
  const navSet = theme?.layout.navSet ?? personaNavSet;
  const navigation = navFor(navSet);
  const mobilePrimary = navigation.filter((item) => BOTTOM_NAV.includes(item));
  const mobileOverflow = navigation.filter((item) => !BOTTOM_NAV.includes(item));

  // The boot payload owns `data-nav`; the shell only owns the collapse
  // preference, but must keep the attribute in sync with the fallback too.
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
    if (!logout.isPending) logout.mutate();
  }, [logout]);

  const onMarkAllRead = useCallback(() => markAllRead(), [markAllRead]);

  const onOpenProfile = useCallback(() => {
    void navigate({ to: "/profile" });
  }, [navigate]);

  // /about is public (outside the auth guard), so navigating to it would unmount
  // the player; a new tab keeps playback and the shell state intact.
  const onOpenAbout = useCallback(() => {
    window.open("/about", "_blank", "noopener,noreferrer");
  }, []);

  const [replaying, setReplaying] = useState(false);
  const onReplayTour = useCallback(() => setReplaying(true), []);

  const toggleEasyReading = easyReading.toggle;
  const onToggleEasyReading = useCallback(() => toggleEasyReading(), [toggleEasyReading]);

  // Stable slice so the memoized top bar doesn't re-render when the shell does.
  const activity = useMemo(() => feed.slice(0, 3), [feed]);

  return (
    <PosterHoverProvider>
      {replaying && <TourReplay onClose={() => setReplaying(false)} />}
      <div className="min-h-screen">
        <a
          href="#main-content"
          className="sr-only z-50 rounded-md bg-surface-container-high px-4 py-2 text-sm text-on-surface focus:not-sr-only focus:fixed focus:start-4 focus:top-4"
        >
          {strings.common.skipToContent}
        </a>
        <ShellTopBar
          onSearch={onSearch}
          activity={activity}
          onMarkAllRead={onMarkAllRead}
          onSignOut={onSignOut}
          onOpenProfile={onOpenProfile}
          onOpenAbout={onOpenAbout}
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
          topNav={nav === "top" ? navigation : undefined}
        />
        {nav === "rail" ? (
          <ShellRail isAdmin={isAdmin} collapsed={railCollapsed} />
        ) : nav === "tiles" ? (
          <ShellNavStrip variant="tiles" isAdmin={isAdmin} />
        ) : null}
        <main
          id="main-content"
          className="shell-main transition-padding duration-300 ease-out"
        >
          <div className="content-main px-gutter-mobile md:px-gutter-desktop" data-admin={inAdmin || undefined} data-sidebar={showAdminNav || undefined}>
            {showAdminNav && (
              <nav className="admin-dock hidden lg:flex" aria-label={strings.admin.title}>
                <AdminSidebarNav />
              </nav>
            )}
            <div className="min-w-0">
              {logout.isError && (
                <Banner variant="error" role="alert">
                  {strings.auth.logoutUnconfirmed}{" "}
                  <Button variant="ghost" onClick={onSignOut}>{strings.error.retry}</Button>
                </Banner>
              )}
              {/* Keep the navigation mounted while a lazy page loads. */}
              <Suspense fallback={<RouteFallback />}>
                <Outlet />
              </Suspense>
            </div>
          </div>
        </main>
        <ShellBottomNav
          isAdmin={isAdmin}
          primary={nav === "bottom"}
          items={mobilePrimary}
          overflow={mobileOverflow}
        />
      </div>
    </PosterHoverProvider>
  );
}
