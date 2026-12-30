import { useEffect, useState, type FormEvent } from "react";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { KeyRound, LogIn, User } from "lucide-react";
import { AuthCard, AuthField, AuthLayout } from "@/components/auth/AuthLayout";
import { Banner } from "@/components/ui/Banner";
import { Button } from "@/components/ui/Button";
import { MarinerMark } from "@/components/mariner-logo/MarinerMark";
import { useCurrentUser, useLogin, useRegistrationOpen } from "@/hooks/use-auth";
import { apiErrorMessage, isApiError, isSafeRedirectPath } from "@/lib/api";
import { useSetupDestination } from "@/hooks/use-setup";
import { assignDocument } from "@/lib/navigation";
import { strings } from "@/lib/strings";

export function LoginPage() {
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const login = useLogin();
  const setupDestination = useSetupDestination();
  const [submitting, setSubmitting] = useState(false);
  const navigate = useNavigate();
  const { data: user, isLoading: userLoading, error: userError } = useCurrentUser();
  const registration = useRegistrationOpen();
  // `redirect` is validated as a same-origin path before it reaches the page.
  const search = useSearch({ from: "/login" });
  const sessionExpired = search.reason === "expired";

  useEffect(() => {
    if (userLoading || submitting) return;
    if (user && !userError) void navigate({ to: "/" });
    else if (!registration.isError && registration.data === true) void navigate({ to: "/register" });
  }, [userLoading, submitting, user, userError, registration.data, registration.isError, navigate]);

  async function onSubmit(event: FormEvent) {
    event.preventDefault();
    try {
      setSubmitting(true);
      const account = await login.mutateAsync({ username, password });
      // Session-expired redirects carry the original target — send the user back there.
      if (search.redirect && (search.redirect !== "/" || sessionExpired) && isSafeRedirectPath(search.redirect)) {
        assignDocument(search.redirect);
      } else {
        assignDocument(account.is_admin ? await setupDestination() : "/");
      }
    } catch {
      setSubmitting(false);
    }
  }

  const errorMessage = login.error
    ? isApiError(login.error)
      ? apiErrorMessage(login.error)
      : strings.auth.invalidCredentials
    : null;

  // Hold the screen until both gates settle: first-run picks the screen,
  // session picks where to go.
  if (userLoading || registration.isLoading) {
    return (
      <AuthLayout>
        <div className="flex min-h-72 items-center justify-center text-on-surface-variant">
          {strings.auth.loading}
        </div>
      </AuthLayout>
    );
  }

  return (
    <AuthLayout>
      <div className="flex w-full max-w-md flex-col gap-3">
        {registration.isError && (
          <Banner variant="error" role="alert">
            {strings.setup.discoveryError}
            <Button onClick={() => void registration.refetch()}>{strings.error.retry}</Button>
          </Banner>
        )}
        {sessionExpired && <Banner variant="neutral">{strings.auth.sessionExpired}</Banner>}
        <AuthCard
          icon={<MarinerMark className="h-50 w-50" aria-hidden="true" />}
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
                invalid={!!errorMessage}
                required
              />
              <AuthField
                id="password"
                label={strings.auth.password}
                icon={<KeyRound className="h-5 w-5" />}
                value={password}
                onChange={(event) => setPassword(event.target.value)}
                autoComplete="current-password"
                placeholder={strings.auth.passwordPlaceholder}
                type="password"
                invalid={!!errorMessage}
                required
              />
            </div>

            {errorMessage && (
              <Banner variant="error" role="alert">
                {errorMessage}
              </Banner>
            )}

            <Button type="submit" variant="accent" size="lg" className="w-full" disabled={submitting || login.isPending}>
              {submitting ? strings.auth.signingIn : strings.auth.signIn}
              <LogIn className="h-4 w-4" aria-hidden="true" />
            </Button>
          </form>
        </AuthCard>
      </div>
    </AuthLayout>
  );
}
