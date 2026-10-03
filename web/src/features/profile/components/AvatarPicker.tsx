import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import { AVATAR_KEYS } from "@/features/profile/lib/avatar-art";

export interface AvatarPickerProps {
  /** The selected built-in key; `null` = initials fallback. */
  value: string | null;
  /** Name used for the initials fallback preview. */
  displayName: string;
  onSelect: (key: string | null) => void;
  disabled?: boolean;
}

function initialsOf(name: string): string {
  return (
    name
      .split(/\s+/)
      .filter(Boolean)
      .slice(0, 2)
      .map((part) => part.charAt(0).toUpperCase())
      .join("") || "?"
  );
}

/** Built-in avatar grid with an initials-fallback choice. A well-formed but
 *  unknown key (from another build) simply isn't selected here. */
export function AvatarPicker({ value, displayName, onSelect, disabled }: AvatarPickerProps) {
  return (
    <div
      role="radiogroup"
      aria-label={strings.profile.avatar.title}
      className="grid max-h-64 grid-cols-6 gap-2 overflow-y-auto pr-1 sm:grid-cols-8"
    >
      <button
        type="button"
        role="radio"
        aria-checked={value === null}
        aria-label={strings.profile.avatar.initials}
        disabled={disabled}
        onClick={() => onSelect(null)}
        className={cn(
          "flex h-12 w-12 items-center justify-center rounded-full border text-sm font-medium",
          value === null
            ? "border-accent-sea-glass ring-2 ring-accent-sea-glass/40"
            : "border-outline-variant hover:border-accent-sea-glass/60",
          disabled && "opacity-50",
        )}
      >
        {initialsOf(displayName)}
      </button>
      {AVATAR_KEYS.map((key) => (
        <button
          key={key}
          type="button"
          role="radio"
          aria-checked={value === key}
          aria-label={key}
          disabled={disabled}
          onClick={() => onSelect(key)}
          className={cn(
            "h-12 w-12 overflow-hidden rounded-full border",
            value === key
              ? "border-accent-sea-glass ring-2 ring-accent-sea-glass/40"
              : "border-outline-variant hover:border-accent-sea-glass/60",
            disabled && "opacity-50",
          )}
        >
          <img src={`/avatars/${key}.webp`} alt="" className="h-full w-full object-cover" />
        </button>
      ))}
    </div>
  );
}
