import { Outlet, useLocation, useNavigate } from "@tanstack/react-router";
import { useEffect, useState, type ReactNode } from "react";
import { LoadingState } from "@/components/ui/LoadingState";
import { SessionRequired, useCurrentUser } from "@/hooks/use-auth";
import { Banner } from "@/components/ui/Banner";
import { Button } from "@/components/ui/Button";
import { ErrorState } from "@/components/ui/ErrorState";
import { isSafeRedirectPath } from "@/lib/api";
import { PlayerProvider } from "@/features/player/PlayerProvider";
import { strings } from "@/lib/strings";

/** Renders the protected subtree only when a session exists (the httpOnly cookie is the session; the client never stores a token). */
export function AuthGuard() {
  const { data: user, error, isLoading, refetch, isFetching } = useCurrentUser();
  const navigate = useNavigate();
  const location = useLocation();

  useEffect(() => {
    // Skip when already on the login screen: this layout stays mounted during the pending navigation,
    // and the effect would otherwise re-fire on the growing /login URL forever.
    if (error instanceof SessionRequired && location.pathname !== "/login") {
      const target = location.pathname + location.searchStr;
      void navigate({
        to: "/login",
        replace: true,
        search: {
          redirect: isSafeRedirectPath(target) ? target : "/",
          ...(error.expired ? { reason: "expired" as const } : {}),
        },
      });
    }
  }, [error, navigate, location.pathname, location.searchStr]);

  const retry = (
    <Button variant="ghost" disabled={isFetching} onClick={() => void refetch()}>
      {strings.error.retry}
    </Button>
  );
  if (!user && error && !(error instanceof SessionRequired)) {
    return <ErrorState title={strings.auth.sessionUnavailable} action={retry} className="min-h-screen" />;
  }

  // While loading OR redirecting, keep showing the loading state instead of a blank frame.
  if (isLoading || error instanceof SessionRequired || !user) {
    return <LoadingState label={strings.common.loading} className="min-h-screen" />;
  }

  // The player engine lives above both the app shell and the player route so its <video> element and
  // HLS session survive navigation — the mini-player floats over the app with the same session.
  return (
    <PlayerProvider
      key={user.id}
      viewerId={user.id}
      notice={error && <SessionWarning retry={retry} />}
    >
      <Outlet />
    </PlayerProvider>
  );
}

function SessionWarning({ retry }: { retry: ReactNode }) {
  const [dismissed, setDismissed] = useState(false);
  if (dismissed) return null;
  return (
    <Banner variant="warning" className="fixed inset-x-3 top-28 z-50 mx-auto max-w-md rounded-lg shadow-lg">
      {strings.auth.sessionUnavailable}
      <span className="flex flex-wrap gap-2">
        {retry}
        <Button variant="ghost" onClick={() => setDismissed(true)}>{strings.common.close}</Button>
      </span>
    </Banner>
  );
}
