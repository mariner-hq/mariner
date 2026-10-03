import { useState } from "react";
import { Check } from "lucide-react";
import { Button } from "@/components/ui/Button";
import { Select } from "@/components/ui/Select";
import { FIELD_INPUT_CLASSES as adminInputClasses, CONTENT_RATINGS } from "@/lib/constants";
import { isApiError } from "@/lib/api";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import { useUpdateUser } from "@/hooks/use-admin-users";
import { AvatarPicker } from "@/features/profile/components/AvatarPicker";
import type { components } from "@/types/api";

type UserResponse = components["schemas"]["UserResponse"];

const KIND_OPTIONS = [
  { value: "standard", label: strings.profile.kinds.standard },
  { value: "kid", label: strings.profile.kinds.kid },
  { value: "grandparent", label: strings.profile.kinds.grandparent },
];

export interface ParentalTabProps {
  /** The user being edited — identity + admin flag for the full-replace PUT. */
  userId: string;
  user: UserResponse;
}

/** Parental-controls tab — persona/avatar, maximum content rating, and session
 *  PIN, saved through `PUT /api/v1/users/{id}` with a real error surface
 *  (strings.admin.users.errorSaving). */
export function ParentalTab({ userId, user }: ParentalTabProps) {
  const updateUser = useUpdateUser();
  // Seeded from the server row at mount; the tab remounts per user (the page
  // keys it by id), so no cross-user stale drafts.
  const [maxRating, setMaxRating] = useState(user.profile.max_content_rating ?? "");
  const [kind, setKind] = useState(user.profile.kind);
  const [avatarKey, setAvatarKey] = useState<string | null>(user.profile.avatar_key ?? null);
  // The API never exposes the PIN hash — the field starts empty and only a
  // fresh value is sent; an empty field sends `null` (clears it).
  const [pin, setPin] = useState("");
  const [saved, setSaved] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);

  async function save() {
    setSaveError(null);
    try {
      await updateUser.mutateAsync({
        id: userId,
        body: {
          display_name: user.display_name ?? null,
          is_admin: user.is_admin,
          max_content_rating: maxRating || null,
          pin: pin || null,
          kind,
          // Omitted when unset so the backend preserves the current avatar
          // (clearing it is the owner's job on /profile).
          ...(avatarKey ? { avatar_key: avatarKey } : {}),
        },
      });
      setSaved(true);
    } catch (err) {
      setSaveError(isApiError(err) ? err.message : strings.admin.users.errorSaving);
    }
  }

  return (
    <section className="space-y-5" aria-label={strings.admin.users.parental}>
      <div className="space-y-2">
        <label htmlFor="user-kind" className="block text-label-md uppercase tracking-wider text-on-surface-variant">
          {strings.admin.users.persona}
        </label>
        <Select
          id="user-kind"
          value={kind}
          onChange={(event) => {
            setKind(event.target.value);
            setSaved(false);
          }}
          options={KIND_OPTIONS}
          className="w-full"
        />
      </div>
      <div className="space-y-2">
        <span className="block text-label-md uppercase tracking-wider text-on-surface-variant">
          {strings.admin.users.avatar}
        </span>
        <AvatarPicker
          value={avatarKey}
          displayName={user.profile.display_name}
          onSelect={(key) => {
            setAvatarKey(key);
            setSaved(false);
          }}
        />
      </div>
      <div className="space-y-2">
        <label htmlFor="max-rating" className="block text-label-md uppercase tracking-wider text-on-surface-variant">
          {strings.admin.users.maxRating}
        </label>
        <Select
          id="max-rating"
          value={maxRating}
          onChange={(event) => {
            setMaxRating(event.target.value);
            setSaved(false);
          }}
          options={[{ value: "", label: strings.admin.users.noLimit }, ...CONTENT_RATINGS.map((rating) => ({ value: rating, label: rating }))]}
          className="w-full"
        />
      </div>
      <div className="space-y-2">
        <label htmlFor="pin" className="block text-label-md uppercase tracking-wider text-on-surface-variant">
          {strings.admin.users.pin}
        </label>
        <input
          id="pin"
          type="password"
          inputMode="numeric"
          maxLength={8}
          value={pin}
          onChange={(event) => {
            setPin(event.target.value.replace(/\D/g, ""));
            setSaved(false);
          }}
          placeholder={strings.admin.users.pinPlaceholder}
          className={cn(adminInputClasses, "py-2")}
        />
        <p className="text-xs text-on-surface-variant">{strings.admin.users.pinHint}</p>
      </div>
      <div className="flex items-center gap-3">
        {saved && (
          <span role="status" aria-live="polite" className="flex items-center gap-1.5 text-sm text-accent-sea-glass">
            <Check className="h-4 w-4" aria-hidden="true" />
            {strings.admin.users.saved}
          </span>
        )}
        {saveError && (
          <span role="alert" className="text-sm text-error">
            {saveError}
          </span>
        )}
        <Button variant="accent" onClick={() => void save()} disabled={updateUser.isPending} className="ml-auto">
          {updateUser.isPending ? strings.admin.users.saving : strings.admin.users.save}
        </Button>
      </div>
    </section>
  );
}
