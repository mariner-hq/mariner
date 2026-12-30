import { useEffect, useState, type FormEvent } from "react";
import { KeyRound, Lock, Sailboat, User } from "lucide-react";
import { AuthCard, AuthField, AuthLayout } from "@/components/auth/AuthLayout";
import { Banner } from "@/components/ui/Banner";
import { Button } from "@/components/ui/Button";
import { MarinerMark } from "@/components/mariner-logo/MarinerMark";
import { useRegister, useRegistrationOpen } from "@/hooks/use-auth";
import { apiErrorMessage, isApiError } from "@/lib/api";
import { assignDocument } from "@/lib/navigation";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

/** Password strength tiers: 8 chars is the server floor, 12+ reads as strong. */
type PasswordStrength = "none" | "weak" | "fair" | "strong";

function passwordStrength(password: string): PasswordStrength {
  if (password.length === 0) return "none";
  if (password.length < 8) return "weak";
  if (password.length < 12) return "fair";
  return "strong";
}

const STRENGTH_META: Record<
  Exclude<PasswordStrength, "none">,
  { label: string; barClass: string; labelClass: string; bars: number }
> = {
  weak: { label: strings.auth.passwordStrengthWeak, barClass: "bg-error", labelClass: "text-error", bars: 1 },
  fair: { label: strings.auth.passwordStrengthFair, barClass: "bg-accent-sea-glass/60", labelClass: "text-accent-sea-glass", bars: 2 },
  strong: { label: strings.auth.passwordStrengthStrong, barClass: "bg-accent-sea-glass", labelClass: "text-accent-sea-glass", bars: 3 },
};

export function RegisterPage() {
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [displayName, setDisplayName] = useState("");
  const register = useRegister();
  const registration = useRegistrationOpen();
  const closed = registration.data === false && !registration.isError && !register.isPending && !register.isSuccess;

  useEffect(() => {
    if (closed) assignDocument("/login");
  }, [closed]);

  if (registration.isError) {
    return (
      <AuthLayout>
        <Banner variant="error" role="alert">{strings.setup.discoveryError}</Banner>
        <Button onClick={() => void registration.refetch()}>{strings.error.retry}</Button>
        <a href="/login">{strings.auth.loginTitle}</a>
      </AuthLayout>
    );
  }
  if (registration.isLoading || closed) return <AuthLayout>{strings.auth.loading}</AuthLayout>;

  async function onSubmit(event: FormEvent) {
    event.preventDefault();
    try {
      await register.mutateAsync({ username, password, display_name: displayName || null });
      // Registration only succeeds when no users exist (first-run); a full load resolves the new
      // session's theme from the boot payload before paint.
      assignDocument("/setup");
    } catch {
      // error surfaced in the banner below
    }
  }

  const errorMessage = register.error
    ? isApiError(register.error) && register.error.code !== "no_data"
      ? apiErrorMessage(register.error)
      : strings.auth.registrationUnconfirmed
    : null;

  const strength = passwordStrength(password);
  const strengthMeta = strength === "none" ? null : STRENGTH_META[strength];

  return (
    <AuthLayout>
      <AuthCard
        icon={<MarinerMark className="h-50 w-50" aria-hidden="true" />}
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
              id="display-name"
              label={strings.auth.displayName}
              icon={<Sailboat className="h-5 w-5" />}
              value={displayName}
              onChange={(event) => setDisplayName(event.target.value)}
              autoComplete="name"
              placeholder={strings.auth.displayNameHint}
            />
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
              id="password"
              label={strings.auth.password}
              icon={<KeyRound className="h-5 w-5" />}
              value={password}
              onChange={(event) => setPassword(event.target.value)}
              autoComplete="new-password"
              placeholder={strings.auth.passwordPlaceholder}
              type="password"
              aria-describedby="password-strength"
              required
            />
            <div id="password-strength" className="flex items-center gap-3">
              <div className="flex gap-1" aria-hidden="true">
                {[0, 1, 2].map((bar) => (
                  <span
                    key={bar}
                    className={cn(
                      "h-1 w-8 rounded-full transition-colors",
                      strengthMeta && bar < strengthMeta.bars ? strengthMeta.barClass : "bg-outline-variant/50",
                    )}
                  />
                ))}
              </div>
              {strengthMeta ? (
                <span className={cn("text-label-md uppercase tracking-wider", strengthMeta.labelClass)}>
                  {strengthMeta.label}
                </span>
              ) : (
                <span className="text-label-md text-on-surface-variant">{strings.auth.passwordMinHint}</span>
              )}
              {strength === "weak" && (
                <span className="text-label-md text-on-surface-variant">{strings.auth.passwordMinHint}</span>
              )}
            </div>
          </div>

          {errorMessage && (
            <Banner variant="error" role="alert">
              {errorMessage}
            </Banner>
          )}

          <div className="flex flex-col gap-4">
            <Button type="submit" variant="accent" size="lg" className="w-full" disabled={register.isPending}>
              {register.isPending ? strings.auth.registering : strings.auth.register}
            </Button>
            <p className="flex items-center justify-center gap-1.5 text-label-md uppercase tracking-wider text-on-surface-variant">
              <Lock className="h-3.5 w-3.5" aria-hidden="true" />
              {strings.auth.localAuthOnly}
            </p>
          </div>
        </form>
      </AuthCard>
    </AuthLayout>
  );
}
