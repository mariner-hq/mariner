import { useEffect, useState } from "react";
import { Button } from "@/components/ui/Button";
import { ConfirmDialog } from "@/components/ui/ConfirmDialog";
import { Banner } from "@/components/ui/Banner";
import { Input } from "@/components/ui/Input";
import { Label } from "@/components/ui/Label";
import { Switch } from "@/components/ui/Switch";
import { apiErrorMessage, isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";
import { useCurrentUser, useLogout } from "@/hooks/use-auth";
import { assignDocument, reloadDocument } from "@/lib/navigation";
import { useSetMyTheme, useUpdateProfile } from "@/features/profile/hooks/use-profile";
import { useThemes } from "@/features/theming/hooks/use-themes";
import { useThemeEngineEnabled } from "@/features/theming/hooks/use-theme";
import {
  usePreferences,
  useResetPreference,
  useSetPreference,
} from "@/features/profile/hooks/use-preferences";
import { useEasyReading } from "@/features/profile/hooks/use-easy-reading";
import { profileKindLabel } from "@/features/profile/lib/kind-label";
import {
  INTERFACE_LANGUAGE_KEY,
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
import { ThemePicker } from "@/features/profile/components/ThemePicker";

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

export function ProfilePage() {
  const { data: user, isLoading } = useCurrentUser();
  const updateProfile = useUpdateProfile();
  const setMyTheme = useSetMyTheme();
  const {
    data: themes = [],
    isPending: themesLoading,
    isError: themesError,
    refetch: refetchThemes,
  } = useThemes();
  const engineEnabled = useThemeEngineEnabled();
  const { data: preferences, isLoading: prefsLoading, isError: prefsError } = usePreferences();
  const setPreference = useSetPreference();
  const resetPreference = useResetPreference();
  const easyReading = useEasyReading();
  const [name, setName] = useState<string | null>(null);
  const [passwordOpen, setPasswordOpen] = useState(false);
  const [logoutAccount, setLogoutAccount] = useState<string | null>(null);
  const logout = useLogout(() => assignDocument("/login"));
  const accountChanged = isApiError(logout.error) && logout.error.code === "conflict";
  const [pendingTheme, setPendingTheme] = useState<string | null>(null);

  const groups = groupBySection(preferences ?? []);
  const updateProfileMutate = updateProfile.mutate;

  /* Changing the interface language reloads the document so module-level string
     tables and `<html lang dir>` re-resolve from the boot payload. "Match my
     device" resets the override instead of storing a value. */
  function changePreference(key: string, value: unknown) {
    if (key !== INTERFACE_LANGUAGE_KEY) {
      setPreference.mutate({ key, value });
      return;
    }
    if (value === "") {
      resetPreference.mutate(key, { onSuccess: reloadDocument });
    } else {
      setPreference.mutate({ key, value }, { onSuccess: reloadDocument });
    }
  }

  function resetPreferenceToDefault(key: string) {
    if (key === INTERFACE_LANGUAGE_KEY) {
      resetPreference.mutate(key, { onSuccess: reloadDocument });
    } else {
      resetPreference.mutate(key);
    }
  }

  /* The wait-before-next-episode control is meaningless while autoplay is off —
     disable it without touching its stored value. */
  const autoplayOff =
    preferences?.find((preference) => preference.key === "playback.autoplay_next")?.value === false;

  /* Auto-save the display name, debounced; skips the initial/unchanged value
     and an empty name. */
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
  // A saved theme that was deleted falls back to "System default".
  const selectedTheme = themes.some((theme) => theme.id === profile.theme_id)
    ? (profile.theme_id ?? "")
    : "";
  const displayedTheme = pendingTheme ?? selectedTheme;
  const selectedThemeName = themes.find((theme) => theme.id === profile.theme_id)?.name ?? null;

  function selectAvatar(key: string | null) {
    updateProfile.mutate({ display_name: displayName, avatar_key: key });
  }

  const nameSaveError = isApiError(updateProfile.error) ? apiErrorMessage(updateProfile.error) : null;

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
        {!engineEnabled && (
          <Banner variant="warning" role="status" className="rounded-lg">
            {strings.profile.appearance.engineDisabled(selectedThemeName)}
          </Banner>
        )}
        <ThemePicker
          themes={themes}
          selected={displayedTheme}
          loading={themesLoading}
          error={themesError}
          applying={setMyTheme.isPending}
          onSelect={(themeId) => {
            setPendingTheme(themeId);
            setMyTheme.mutate(
              { theme_id: themeId === "" ? null : themeId },
              { onError: () => setPendingTheme(null) },
            );
          }}
          onRetry={() => void refetchThemes()}
        />
        {setMyTheme.isError && (
          <p role="alert" className="text-sm text-error">
            {isApiError(setMyTheme.error)
              ? apiErrorMessage(setMyTheme.error)
              : strings.profile.appearance.saveError}
          </p>
        )}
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
                    onChange={changePreference}
                    onReset={resetPreferenceToDefault}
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
          <div className="mb-3 flex flex-wrap gap-2">
            <Button asChild variant="outline"><a href="/connect">{strings.connect.title}</a></Button>
            <Button variant="ghost" disabled={accountChanged || logout.isPending} onClick={() => {
              logout.reset();
              setLogoutAccount(user.id);
            }}>{strings.connect.everywhere}</Button>
          </div>
          {accountChanged && <Banner variant="error" role="alert">{strings.connect.changed}</Banner>}
          <DeviceList />
          <ConfirmDialog
            open={logoutAccount === user.id && !accountChanged}
            onOpenChange={(open) => { if (!open && !logout.isPending) setLogoutAccount(null); }}
            title={strings.connect.everywhere}
            description={`${strings.shell.atUsername(user.username)}: ${strings.connect.confirm}`}
            confirmLabel={strings.connect.everywhere}
            busyLabel={strings.common.loading}
            busy={logout.isPending}
            error={logout.isError}
            errorMessage={strings.auth.logoutUnconfirmed}
            onConfirm={() => {
              if (logoutAccount === user.id) logout.mutate({ everywhereFor: logoutAccount });
            }}
          />
        </div>
      </ProfileSection>

      <ChangePasswordDialog open={passwordOpen} onOpenChange={setPasswordOpen} />
    </div>
  );
}
