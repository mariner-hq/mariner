import { useState, type FormEvent } from "react";
import { useNavigate } from "@tanstack/react-router";
import { KeyRound, Sailboat, User } from "lucide-react";
import { AuthCard, AuthField, AuthLayout } from "@/components/auth/auth-layout";
import { Banner } from "@/components/ui/banner";
import { Button } from "@/components/ui/button";
import { MarinerLogo } from "@/components/mariner-logo/logo";
import { useRegister } from "@/hooks/use-auth";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";

export function RegisterPage() {
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [displayName, setDisplayName] = useState("");
  const register = useRegister();
  const navigate = useNavigate();

  async function onSubmit(event: FormEvent) {
    event.preventDefault();
    try {
      await register.mutateAsync({ username, password, display_name: displayName || null });
      await navigate({ to: "/" });
    } catch {
      // error surfaced in the banner below
    }
  }

  const errorMessage = register.error
    ? isApiError(register.error)
      ? register.error.message
      : strings.auth.registrationClosed
    : null;

  return (
    <AuthLayout>
      <AuthCard
        icon={<MarinerLogo size={28} aria-hidden="true" />}
        title={strings.auth.registerTitle}
        subtitle={strings.auth.registerSubtitle}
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
              placeholder={strings.auth.chooseUsername}
              required
            />
            <AuthField
              id="display-name"
              label={strings.auth.displayName}
              icon={<Sailboat className="h-5 w-5" />}
              value={displayName}
              onChange={(event) => setDisplayName(event.target.value)}
              autoComplete="name"
              placeholder={strings.auth.displayNameHint}
            />
            <AuthField
              id="password"
              label={strings.auth.password}
              icon={<KeyRound className="h-5 w-5" />}
              value={password}
              onChange={(event) => setPassword(event.target.value)}
              autoComplete="new-password"
              placeholder={strings.auth.passwordPlaceholder}
              type="password"
              required
            />
          </div>

          {errorMessage && (
            <Banner variant="error" role="alert">
              {errorMessage}
            </Banner>
          )}

          <Button type="submit" variant="accent" size="lg" className="w-full" disabled={register.isPending}>
            {register.isPending ? strings.auth.registering : strings.auth.register}
          </Button>
        </form>
      </AuthCard>
    </AuthLayout>
  );
}
