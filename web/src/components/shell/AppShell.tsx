import { useCallback, useEffect, useMemo } from "react";
import { Suspense } from "react";
import { Outlet, useNavigate } from "@tanstack/react-router";
import { ShellBottomNav } from "@/components/shell/ShellBottomNav";
import { ShellRail } from "@/components/shell/ShellRail";
import { ShellTopBar } from "@/components/shell/ShellTopBar";
import { BOTTOM_NAV, REQUESTS_NAV } from "@/components/shell/ShellNav";
import { RouteFallback } from "@/components/ui/RouteFallback";
import { PosterHoverProvider } from "@/components/media/PosterHoverProvider";
import { useActivityEntries } from "@/hooks/use-activity";
import { useCurrentUser, useLogout } from "@/hooks/use-auth";
import { useRailCollapsed } from "@/hooks/use-rail-collapsed";
import { usePartyPresenceSync } from "@/features/party/hooks/use-party-presence";
import {
  usePendingRequestCount,
  useRequestEventsSync,
} from "@/features/requests/hooks/use-admin-requests";
import { useCurrentProfile } from "@/features/profile/hooks/use-profile";
import { useResetPreference } from "@/features/profile/hooks/use-preferences";
import { useEasyReading, EasyReadingProvider } from "@/features/profile/hooks/use-easy-reading";
import { avatarUrl } from "@/features/profile/lib/avatar-art";
import { asPersonaKind } from "@/features/personas/lib/persona";
import { shellFor } from "@/features/personas/lib/shells";
import { PersonaTileNav } from "@/features/personas/components/PersonaTileNav";
import { PersonaProvider } from "@/features/personas/hooks/use-persona";
import { TOUR_COMPLETION_KEY } from "@/lib/onboarding";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/** App shell — glass top bar + full-height collapsible left rail + mobile
 *  bottom nav. Owns the Easy Reading provider so the shell toggle and the
 *  profile page share one value. */
const BOTTOM_NAV_WITH_REQUESTS = [...BOTTOM_NAV, REQUESTS_NAV] as const;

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
  // Request facts refresh both the requester list and the admin badge from the
  // same SSE connection the party presence hook already opened.
  useRequestEventsSync();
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
  // One count query for the admin chrome; the nav components receive the value.
  const { data: pendingRequests = 0 } = usePendingRequestCount(isAdmin);

  // The viewer's persona selects the shell layout and capability flags; the
  // attribute drives the CSS token/scale overrides (grandparent type scale).
  const persona = asPersonaKind(profile?.kind);
  const variant = shellFor(persona);
  // Standard non-admins get the request inbox in the mobile bar too; admins
  // already have the admin rail, and persona shells keep their simple nav.
  const bottomItems =
    variant.layout === "rail"
      ? isAdmin
        ? BOTTOM_NAV
        : BOTTOM_NAV_WITH_REQUESTS
      : variant.nav;

  useEffect(() => {
    document.documentElement.dataset.persona = persona;
    return () => {
      delete document.documentElement.dataset.persona;
    };
  }, [persona]);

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
    <PersonaProvider kind={persona}>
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
          hasRail={variant.layout === "rail"}
          railCollapsed={railCollapsed}
          onToggleRail={toggleRail}
        />
        {variant.layout === "rail" ? (
          <ShellRail
            isAdmin={isAdmin}
            collapsed={railCollapsed}
            pendingRequests={pendingRequests}
          />
        ) : (
          <PersonaTileNav persona={persona} nav={variant.nav} />
        )}
        <main
          id="main-content"
          className={cn(
            "pb-24 transition-padding duration-300 ease-out",
            variant.layout === "rail"
              ? cn("pt-24", railCollapsed ? "lg:pl-28" : "lg:pl-72")
              : "pt-44 lg:pt-48",
          )}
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
          items={bottomItems}
          largeTargets={variant.capabilities.largeTargets}
        />
        </div>
      </PosterHoverProvider>
    </PersonaProvider>
  );
}
