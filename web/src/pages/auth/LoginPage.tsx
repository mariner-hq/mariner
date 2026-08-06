import { useEffect, useState, type FormEvent } from "react";
import { useNavigate } from "@tanstack/react-router";
import { Fingerprint, KeyRound, LogIn, Sailboat, User } from "lucide-react";
import { AuthCard, AuthField, AuthLayout } from "@/components/auth/auth-layout";
import { Banner } from "@/components/ui/banner";
import { Button } from "@/components/ui/button";
import { useCurrentUser, useLogin } from "@/hooks/use-auth";
import { isApiError } from "@/lib/api";
import { DEMO_MODE } from "@/lib/demo-mode";
import { strings } from "@/lib/strings";

export function LoginPage() {
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const login = useLogin();
  const navigate = useNavigate();
  const { data: user, isLoading, error } = useCurrentUser();

  // Already signed in (e.g. revisited /login with a live session) — go home.
  // Skipped in DEMO_MODE so the auth screens stay browsable.
  useEffect(() => {
    if (!DEMO_MODE && !isLoading && user && !error) {
      void navigate({ to: "/" });
    }
  }, [isLoading, user, error, navigate]);

  async function onSubmit(event: FormEvent) {
    event.preventDefault();
    try {
      await login.mutateAsync({ username, password });
      await navigate({ to: "/" });
    } catch {
      // error surfaced in the banner below
    }
  }

  const errorMessage = login.error
    ? isApiError(login.error)
      ? login.error.message
      : strings.auth.invalidCredentials
    : null;

  return (
    <AuthLayout>
      <AuthCard
        icon={<Sailboat className="h-6 w-6" aria-hidden="true" />}
        title={strings.auth.loginTitle}
        subtitle={strings.auth.loginSubtitle}
      >
        <form
          className="flex flex-col gap-6"
          onSubmit={(event) => {
            void onSubmit(event);
          }}
        >
          <div className="flex flex-col gap-4">
            <AuthField
              id="username"
              label={strings.auth.username}
              icon={<User className="h-5 w-5" />}
              value={username}
              onChange={(event) => setUsername(event.target.value)}
              autoComplete="username"
              placeholder={strings.auth.usernamePlaceholder}
              required
            />
            <AuthField
              id="password"
              label={strings.auth.password}
              icon={<KeyRound className="h-5 w-5" />}
              labelAction={
                <a
                  href="#"
                  className="mr-1 text-label-md text-accent-sea-glass transition-colors hover:text-accent-sea-glass/80"
                >
                  {strings.auth.forgot}
                </a>
              }
              value={password}
              onChange={(event) => setPassword(event.target.value)}
              autoComplete="current-password"
              placeholder="••••••••"
              type="password"
              required
            />
          </div>

          {errorMessage && (
            <Banner variant="error" role="alert">
              {errorMessage}
            </Banner>
          )}

          <div className="mt-1 flex flex-col gap-3">
            <Button type="submit" variant="accent" size="lg" className="w-full" disabled={login.isPending}>
              {login.isPending ? strings.auth.signingIn : strings.auth.signIn}
              <LogIn className="h-4 w-4" aria-hidden="true" />
            </Button>
            <a
              href="/api/v1/auth/oidc/login"
              className="flex w-full items-center justify-center gap-2 rounded-md border border-outline-variant bg-transparent px-4 py-2.5 text-label-md uppercase tracking-wider text-on-surface transition-all duration-200 hover:border-outline hover:bg-surface-container"
            >
              <Fingerprint className="h-4 w-4" aria-hidden="true" />
              {strings.auth.sso}
            </a>
          </div>
        </form>
      </AuthCard>
    </AuthLayout>
  );
}
