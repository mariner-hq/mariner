import { useMemo, useState } from "react";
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
import { useEasyReading } from "@/features/profile/hooks/use-easy-reading";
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
  const { data: preferences, isLoading: prefsLoading, isError: prefsError } = usePreferences();
  const setPreference = useSetPreference();
  const resetPreference = useResetPreference();
  const easyReading = useEasyReading();
  const [name, setName] = useState<string | null>(null);
  const [passwordOpen, setPasswordOpen] = useState(false);

  const groups = useMemo(() => groupBySection(preferences ?? []), [preferences]);

  if (isLoading) {
    return <p className="text-sm text-on-surface-variant">{strings.profile.loading}</p>;
  }
  if (!user) {
    return <p className="text-sm text-error">{strings.profile.preferences.loadError}</p>;
  }

  const profile = user.profile;
  const displayName = name ?? profile.display_name;
  const avatarKey = profile.avatar_key ?? null;
  const isGrandparent = profile.kind === "grandparent";

  function saveName() {
    updateProfile.mutate({ display_name: displayName, avatar_key: avatarKey });
  }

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
          <div className="flex gap-2">
            <Input
              id="profile-name"
              value={displayName}
              placeholder={strings.profile.name.placeholder}
              onChange={(event) => setName(event.target.value)}
            />
            <Button
              variant="accent"
              onClick={saveName}
              disabled={updateProfile.isPending}
            >
              {updateProfile.isPending ? strings.profile.name.saving : strings.profile.name.save}
            </Button>
          </div>
          {nameSaveError && (
            <p role="alert" className="text-sm text-error">
              {nameSaveError}
            </p>
          )}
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
              {profile.kind} · <span className="text-xs">{strings.profile.managed.kindNote}</span>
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
              {sectionPreferences.map((preference) => (
                <PreferenceRow
                  key={preference.key}
                  preference={preference}
                  onChange={(key, value) => setPreference.mutate({ key, value })}
                  onReset={(key) => resetPreference.mutate(key)}
                  disabled={setPreference.isPending || resetPreference.isPending}
                />
              ))}
            </ProfileSection>
          ))}

      <ProfileSection title={strings.profile.sections.accessibility}>
        <div className="flex items-center justify-between gap-3">
          <div>
            <p className="text-sm font-medium text-on-surface">{strings.profile.easyReading.label}</p>
            <p className="text-xs text-on-surface-variant">
              {isGrandparent ? strings.profile.easyReading.forcedNote : strings.profile.easyReading.hint}
            </p>
          </div>
          <Switch
            checked={isGrandparent || easyReading.enabled}
            onCheckedChange={easyReading.setEnabled}
            label={strings.profile.easyReading.label}
            disabled={isGrandparent}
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
            {strings.profile.sessions.title}
          </p>
          <SessionList />
        </div>
      </ProfileSection>

      <ChangePasswordDialog open={passwordOpen} onOpenChange={setPasswordOpen} />
    </div>
  );
}
