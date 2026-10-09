import { useEffect, useState } from "react";
import { useNavigate } from "@tanstack/react-router";
import { Button } from "@/components/ui/Button";
import { Input } from "@/components/ui/Input";
import { Label } from "@/components/ui/Label";
import { Switch } from "@/components/ui/Switch";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import { useCurrentUser } from "@/hooks/use-auth";
import { useUpdateProfile } from "@/features/profile/hooks/use-profile";
import {
  usePreferences,
  useResetPreference,
  useSetPreference,
} from "@/features/profile/hooks/use-preferences";
import { TOUR_COMPLETION_KEY } from "@/features/onboarding/lib/tour-preference";
import { useEasyReading } from "@/features/profile/hooks/use-easy-reading";
import { asPersonaKind } from "@/features/personas/lib/persona";
import {
  sectionLabel,
  type Preference,
} from "@/features/profile/lib/preference-model";
import { ProfileHeader } from "@/features/profile/components/ProfileHeader";
import { AvatarPicker } from "@/features/profile/components/AvatarPicker";
import { ProfileSection } from "@/features/profile/components/ProfileSection";
import { PreferenceRow } from "@/features/profile/components/PreferenceRow";
import { ActivityCard } from "@/features/profile/components/ActivityCard";
import { ChangePasswordDialog } from "@/features/profile/components/ChangePasswordDialog";
import { SessionList } from "@/features/profile/components/SessionList";

function groupBySection(preferences: Preference[]): Array<[string, Preference[]]> {
  const groups = new Map<string, Preference[]>();
  for (const preference of preferences) {
    // Hidden preferences carry product state (e.g. onboarding completion) the
    // client reads but must never render as a settings control.
    if (preference.hidden) continue;
    const list = groups.get(preference.section) ?? [];
    list.push(preference);
    groups.set(preference.section, list);
  }
  return [...groups.entries()];
}

/** The account owner's profile page: identity, preferences, and security. */
export function ProfilePage() {
  const { data: user, isLoading } = useCurrentUser();
  const navigate = useNavigate();
  const updateProfile = useUpdateProfile();
  const { data: preferences, isLoading: prefsLoading, isError: prefsError } = usePreferences();
  const setPreference = useSetPreference();
  const resetPreference = useResetPreference();
  const easyReading = useEasyReading();
  const [name, setName] = useState<string | null>(null);
  const [passwordOpen, setPasswordOpen] = useState(false);

  const groups = groupBySection(preferences ?? []);
  const updateProfileMutate = updateProfile.mutate;

  /* The wait-before-next-episode control only means something when autoplay is
     on — disable it (without touching its stored value) while autoplay is off. */
  const autoplayOff =
    preferences?.find((preference) => preference.key === "playback.autoplay_next")?.value === false;

  /* Auto-save the display name, debounced — the same "edit and it saves"
     model as the preferences. Skips the initial/unchanged value and an empty
     name. */
  useEffect(() => {
    if (name === null || name.trim() === "" || user === undefined) return;
    if (name === user.profile.display_name) return;
    const timeout = window.setTimeout(() => {
      updateProfileMutate({ display_name: name, avatar_key: user.profile.avatar_key ?? null });
    }, 600);
    return () => window.clearTimeout(timeout);
  }, [name, user, updateProfileMutate]);

  if (isLoading) {
    return <p className="text-sm text-on-surface-variant">{strings.profile.loading}</p>;
  }
  if (!user) {
    return <p className="text-sm text-error">{strings.profile.preferences.loadError}</p>;
  }

  const profile = user.profile;
  const displayName = name ?? profile.display_name;
  const avatarKey = profile.avatar_key ?? null;

  function selectAvatar(key: string | null) {
    updateProfile.mutate({ display_name: displayName, avatar_key: key });
  }

  /** Reset the account-scoped tour flag and land on home, where the tour runs. */
  function replayTour() {
    setPreference.mutate(
      { key: TOUR_COMPLETION_KEY, value: false },
      { onSuccess: () => void navigate({ to: "/" }) },
    );
  }

  const nameSaveError = isApiError(updateProfile.error) ? updateProfile.error.message : null;

  return (
    <div className="mx-auto max-w-3xl space-y-6">
      <ProfileSection title={strings.profile.sections.profile}>
        <ProfileHeader
          displayName={displayName}
          kind={profile.kind}
          avatarKey={avatarKey}
        />
        <div className="space-y-1.5">
          <Label htmlFor="profile-name">{strings.profile.name.label}</Label>
          <Input
            id="profile-name"
            value={displayName}
            placeholder={strings.profile.name.placeholder}
            onChange={(event) => setName(event.target.value)}
          />
          <div className="flex items-center gap-2 text-xs">
            {updateProfile.isPending && (
              <span className="text-on-surface-variant">{strings.profile.name.saving}</span>
            )}
            {!updateProfile.isPending && updateProfile.isSuccess && !nameSaveError && (
              <span className="text-accent-sea-glass">{strings.profile.name.saved}</span>
            )}
            {nameSaveError && (
              <span role="alert" className="text-error">
                {nameSaveError}
              </span>
            )}
          </div>
        </div>
        <div>
          <p className="mb-1.5 text-sm font-medium text-on-surface">
            {strings.profile.avatar.title}
          </p>
          <p className="mb-2 text-xs text-on-surface-variant">{strings.profile.avatar.hint}</p>
          <AvatarPicker
            value={avatarKey}
            displayName={displayName}
            onSelect={selectAvatar}
            disabled={updateProfile.isPending}
          />
        </div>
        <dl className="grid grid-cols-2 gap-3 text-sm">
          <div>
            <dt className="text-xs text-on-surface-variant">{strings.profile.managed.kind}</dt>
            <dd className="text-on-surface">
              {strings.profile.kinds[asPersonaKind(profile.kind)]} ·{" "}
              <span className="text-xs">{strings.profile.managed.kindNote}</span>
            </dd>
          </div>
          <div>
            <dt className="text-xs text-on-surface-variant">{strings.profile.managed.rating}</dt>
            <dd className="text-on-surface">
              {profile.max_content_rating ?? strings.profile.managed.noLimit}
            </dd>
          </div>
        </dl>
      </ProfileSection>

      <ProfileSection title={strings.profile.sections.activity}>
        <ActivityCard />
      </ProfileSection>

      {prefsError && (
        <p className="text-sm text-error">{strings.profile.preferences.loadError}</p>
      )}
      {!prefsLoading &&
        groups
          .filter(([section]) => section !== "accessibility")
          .map(([section, sectionPreferences]) => (
            <ProfileSection key={section} title={sectionLabel(section)}>
              {sectionPreferences.map((preference) => {
                const saving =
                  setPreference.isPending && setPreference.variables.key === preference.key;
                const resetting =
                  resetPreference.isPending && resetPreference.variables === preference.key;
                const error =
                  (setPreference.isError && setPreference.variables.key === preference.key) ||
                  (resetPreference.isError && resetPreference.variables === preference.key)
                    ? strings.profile.preferences.saveError
                    : null;
                return (
                  <PreferenceRow
                    key={`${preference.key}:${String(preference.value)}`}
                    preference={preference}
                    onChange={(key, value) => setPreference.mutate({ key, value })}
                    onReset={(key) => resetPreference.mutate(key)}
                    disabled={
                      saving ||
                      resetting ||
                      (preference.key === "playback.next_up_wait" && autoplayOff)
                    }
                    error={error}
                  />
                );
              })}
            </ProfileSection>
          ))}

      <ProfileSection title={strings.profile.sections.accessibility}>
        <div className="flex items-center justify-between gap-3">
          <div>
            <p className="text-sm font-medium text-on-surface">{strings.profile.easyReading.label}</p>
            <p className="text-xs text-on-surface-variant">{strings.profile.easyReading.hint}</p>
          </div>
          <Switch
            checked={easyReading.enabled}
            onCheckedChange={easyReading.setEnabled}
            label={strings.profile.easyReading.label}
          />
        </div>
        <div className="flex items-center justify-between gap-3">
          <div>
            <p className="text-sm font-medium text-on-surface">{strings.profile.tour.title}</p>
            <p className="text-xs text-on-surface-variant">{strings.profile.tour.hint}</p>
          </div>
          <Button variant="outline" size="sm" onClick={replayTour} disabled={setPreference.isPending}>
            {strings.profile.tour.replay}
          </Button>
        </div>
      </ProfileSection>

      <ProfileSection title={strings.profile.sections.security}>
        <div>
          <p className="text-sm font-medium text-on-surface">{strings.profile.password.section}</p>
          <Button variant="outline" className="mt-2" onClick={() => setPasswordOpen(true)}>
            {strings.profile.password.open}
          </Button>
        </div>
        <div>
          <p className="mb-2 text-sm font-medium text-on-surface">
            {strings.profile.sessions.title}
          </p>
          <SessionList />
        </div>
      </ProfileSection>

      <ChangePasswordDialog open={passwordOpen} onOpenChange={setPasswordOpen} />
    </div>
  );
}
