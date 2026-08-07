import { Outlet, useNavigate } from "@tanstack/react-router";
import { useEffect } from "react";
import { useCurrentUser } from "@/hooks/use-auth";
import { strings } from "@/lib/strings";

/**
 * Renders the protected subtree only when a session exists; redirects to
 * /login otherwise. The session is the httpOnly cookie (MAR-032) — the client
 * never stores a token.
 */
export function AuthGuard() {
  const { data: user, error, isLoading } = useCurrentUser();
  const navigate = useNavigate();

  useEffect(() => {
    if (!isLoading && error) {
      void navigate({ to: "/login" });
    }
  }, [isLoading, error, navigate]);

  // While loading OR redirecting (error settles → effect navigates), keep
  // showing the loading state instead of a blank frame.
  if (isLoading || error || !user) {
    return (
      <div className="flex min-h-screen items-center justify-center text-muted-foreground">
        {strings.auth.loading}
      </div>
    );
  }

  return <Outlet />;
}
