import type { KeyboardEvent } from "react";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import { AVATAR_KEYS, avatarUrl } from "@/features/profile/lib/avatar-art";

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

const AVATAR_KEY_INDEX = new Map<string, number>(
  AVATAR_KEYS.map((key, index) => [key, index]),
);

/** Built-in avatar grid with an initials-fallback choice.
 *
 *  Keyboard: a roving tabindex keeps one option tabbable; arrow keys move
 *  between options (ArrowUp/Down step by a row of six). Selecting never
 *  depends on color alone — the initials option carries a text label. */
export function AvatarPicker({ value, displayName, onSelect, disabled }: AvatarPickerProps) {
  const index = value === null ? undefined : AVATAR_KEY_INDEX.get(value);
  const activeIndex = index === undefined ? 0 : index + 1;

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    const handled = [
      "ArrowLeft",
      "ArrowRight",
      "ArrowUp",
      "ArrowDown",
      "Home",
      "End",
    ];
    if (!handled.includes(event.key)) return;
    const buttons = Array.from(
      event.currentTarget.querySelectorAll<HTMLButtonElement>('[role="radio"]'),
    );
    const current = buttons.indexOf(document.activeElement as HTMLButtonElement);
    if (current < 0) return;
    event.preventDefault();
    let next = current;
    if (event.key === "ArrowRight") next = Math.min(buttons.length - 1, current + 1);
    else if (event.key === "ArrowLeft") next = Math.max(0, current - 1);
    else if (event.key === "ArrowDown") next = Math.min(buttons.length - 1, current + 6);
    else if (event.key === "ArrowUp") next = Math.max(0, current - 6);
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = buttons.length - 1;
    buttons[next]?.focus();
  }

  return (
    <div
      role="radiogroup"
      aria-label={strings.profile.avatar.title}
      onKeyDown={onKeyDown}
      className="grid max-h-64 grid-cols-6 gap-2 overflow-y-auto pr-1 sm:grid-cols-8"
    >
      <button
        type="button"
        role="radio"
        aria-checked={value === null}
        aria-label={strings.profile.avatar.initials}
        tabIndex={activeIndex === 0 ? 0 : -1}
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
      {AVATAR_KEYS.map((key, index) => (
        <button
          key={key}
          type="button"
          role="radio"
          aria-checked={value === key}
          aria-label={strings.profile.avatar.option(index + 1)}
          tabIndex={activeIndex === index + 1 ? 0 : -1}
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
          <img
            src={avatarUrl(key) ?? ""}
            alt=""
            loading="lazy"
            decoding="async"
            width={48}
            height={48}
            className="h-full w-full object-cover"
          />
        </button>
      ))}
    </div>
  );
}
