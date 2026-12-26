import { Outlet, useLocation, useNavigate } from "@tanstack/react-router";
import { useEffect } from "react";
import { LoadingState } from "@/components/ui/LoadingState";
import { useCurrentUser } from "@/hooks/use-auth";
import { PlayerProvider } from "@/features/player/PlayerProvider";
import { strings } from "@/lib/strings";

/** Renders the protected subtree only when a session exists (the httpOnly cookie is the session; the client never stores a token). */
export function AuthGuard() {
  const { data: user, error, isLoading } = useCurrentUser();
  const navigate = useNavigate();
  const location = useLocation();

  useEffect(() => {
    // Skip when already on the login screen: this layout stays mounted during the pending navigation,
    // and the effect would otherwise re-fire on the growing /login URL forever.
    if (!isLoading && error && location.pathname !== "/login") {
      // Preserve the target so login can send the user back. No `reason`: /auth/me 401 is also the
      // logged-out baseline, so genuine expiry is flagged by the API middleware instead.
      void navigate({
        to: "/login",
        search: { redirect: location.pathname + location.searchStr },
      });
    }
  }, [isLoading, error, navigate, location.pathname, location.searchStr]);

  // While loading OR redirecting, keep showing the loading state instead of a blank frame.
  if (isLoading || error || !user) {
    return <LoadingState label={strings.common.loading} className="min-h-screen" />;
  }

  // The player engine lives above both the app shell and the player route so its <video> element and
  // HLS session survive navigation — the mini-player floats over the app with the same session.
  return (
    <PlayerProvider key={user.id} viewerId={user.id}>
      <Outlet />
    </PlayerProvider>
  );
}
