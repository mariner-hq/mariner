import { Outlet, useLocation, useNavigate } from "@tanstack/react-router";
import { useEffect } from "react";
import { LoadingState } from "@/components/ui/LoadingState";
import { useCurrentUser } from "@/hooks/use-auth";
import { PlayerProvider } from "@/features/player/PlayerProvider";
import { strings } from "@/lib/strings";

/**
 * Renders the protected subtree only when a session exists; redirects to
 * /login otherwise. The session is the httpOnly cookie (MAR-032) — the client
 * never stores a token.
 */
export function AuthGuard() {
  const { data: user, error, isLoading } = useCurrentUser();
  const navigate = useNavigate();
  const location = useLocation();

  useEffect(() => {
    // Skip once the location is already the login screen: during the
    // navigation's pending transition this layout stays mounted, and the
    // effect would otherwise re-fire with the growing /login URL forever.
    if (!isLoading && error && location.pathname !== "/login") {
      // Preserve where the user was so login can send them back after
      // signing in (P1.5). No `reason`: /auth/me 401 is also the normal
      // logged-out baseline for visitors who never had a session — genuine
      // session expiry is detected by the API middleware, which sets
      // reason=expired itself.
      void navigate({
        to: "/login",
        search: { redirect: location.pathname + location.searchStr },
      });
    }
  }, [isLoading, error, navigate, location.pathname, location.searchStr]);

  // While loading OR redirecting (error settles → effect navigates), keep
  // showing the loading state instead of a blank frame.
  if (isLoading || error || !user) {
    return <LoadingState label={strings.common.loading} className="min-h-screen" />;
  }

  // The player engine lives one level above both the app shell and the
  // player route, so its <video> element and HLS session survive navigation:
  // the player page is chrome, and the mini-player floats over the app with
  // the same session.
  return (
    <PlayerProvider>
      <Outlet />
    </PlayerProvider>
  );
}
