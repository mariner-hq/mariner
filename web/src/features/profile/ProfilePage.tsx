import { useEffect, useMemo, useState } from "react";
import { Button } from "@/components/ui/Button";
import { Input } from "@/components/ui/Input";
import { Label } from "@/components/ui/Label";
import { Switch } from "@/components/ui/Switch";
import { Select } from "@/components/ui/Select";
import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import { useCurrentUser } from "@/hooks/use-auth";
import { useSetMyTheme, useUpdateProfile } from "@/features/profile/hooks/use-profile";
import { useThemes } from "@/features/theming/hooks/use-themes";
import {
  usePreferences,
  useResetPreference,
  useSetPreference,
} from "@/features/profile/hooks/use-preferences";
import { useEasyReading } from "@/features/profile/hooks/use-easy-reading";
import { profileKindLabel } from "@/features/profile/lib/kind-label";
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
import { DeviceList } from "@/features/profile/components/DeviceList";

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
  const updateProfile = useUpdateProfile();
  const setMyTheme = useSetMyTheme();
  const {
    data: themes = [],
    isPending: themesLoading,
    isError: themesError,
  } = useThemes();
  const { data: preferences, isLoading: prefsLoading, isError: prefsError } = usePreferences();
  const setPreference = useSetPreference();
  const resetPreference = useResetPreference();
  const easyReading = useEasyReading();
  const [name, setName] = useState<string | null>(null);
  const [passwordOpen, setPasswordOpen] = useState(false);
  const [themeSelection, setThemeSelection] = useState<string | null>(null);
  const savedTheme = user?.profile.theme_id ?? "";

  // Reset the draft when the server value changes (initial load or a reload).
  useEffect(() => {
    setThemeSelection(savedTheme);
  }, [savedTheme]);

  const themeOptions = useMemo(
    () => [
      { value: "", label: strings.profile.appearance.systemDefault },
      ...themes.map((theme) => ({ value: theme.id, label: theme.name })),
    ],
    [themes],
  );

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
  // A saved theme that was deleted (or a failed catalog read) must render as
  // "System default", not a blank control the browser cannot resolve.
  const effectiveTheme = themeSelection ?? savedTheme;
  const themeValue =
    themesLoading || themes.some((theme) => theme.id === effectiveTheme) ? effectiveTheme : "";
  const themeDirty = effectiveTheme !== savedTheme;

  function selectAvatar(key: string | null) {
    updateProfile.mutate({ display_name: displayName, avatar_key: key });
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
              {profileKindLabel(profile.kind)} ·{" "}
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

      <ProfileSection title={strings.profile.sections.appearance}>
        <div className="space-y-1.5">
          <Label htmlFor="profile-theme">{strings.profile.appearance.theme}</Label>
          <Select
            id="profile-theme"
            value={themeValue}
            onChange={(event) => setThemeSelection(event.target.value)}
            options={themeOptions}
            disabled={setMyTheme.isPending || themesLoading}
          />
          <div className="flex items-center gap-2">
            <Button
              size="sm"
              variant="accent"
              disabled={!themeDirty || setMyTheme.isPending || themesLoading}
              onClick={() =>
                setMyTheme.mutate({ theme_id: effectiveTheme === "" ? null : effectiveTheme })
              }
            >
              {setMyTheme.isPending ? strings.profile.appearance.applying : strings.profile.appearance.apply}
            </Button>
            {themeDirty && (
              <span className="text-xs text-on-surface-variant">
                {strings.profile.appearance.unsaved}
              </span>
            )}
          </div>
          <p className="text-xs text-on-surface-variant">{strings.profile.appearance.hint}</p>
          {themesError && (
            <p role="alert" className="text-xs text-error">
              {strings.profile.appearance.loadError}
            </p>
          )}
          {setMyTheme.isError && (
            <p role="alert" className="text-xs text-error">
              {isApiError(setMyTheme.error)
                ? setMyTheme.error.message
                : strings.profile.appearance.saveError}
            </p>
          )}
        </div>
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
            {strings.profile.devices.title}
          </p>
          <DeviceList />
        </div>
      </ProfileSection>

      <ChangePasswordDialog open={passwordOpen} onOpenChange={setPasswordOpen} />
    </div>
  );
}
