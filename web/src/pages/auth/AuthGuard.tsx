import { Outlet, useNavigate } from "@tanstack/react-router";
import { useEffect } from "react";
import { useCurrentUser } from "@/hooks/use-auth";
import { DEMO_MODE } from "@/lib/demo-mode";
import { strings } from "@/lib/strings";

/**
 * Renders the protected subtree only when a session exists; redirects to
 * /login otherwise. The session is the httpOnly cookie (MAR-032) — the client
 * never stores a token. In DEMO_MODE the gate is open so every screen is
 * browsable without a backend.
 */
export function AuthGuard() {
  const { data: user, error, isLoading } = useCurrentUser();
  const navigate = useNavigate();

  useEffect(() => {
    if (!isLoading && error && !DEMO_MODE) {
      void navigate({ to: "/login" });
    }
  }, [isLoading, error, navigate]);

  if (DEMO_MODE) return <Outlet />;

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
