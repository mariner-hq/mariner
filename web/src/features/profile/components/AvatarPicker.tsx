import type { KeyboardEvent } from "react";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import { CREW, PORTRAITS, avatarSrc, isAvatarKey } from "@/features/profile/lib/avatar-art";

export interface AvatarPickerProps {
  /** `null` = initials fallback. */
  value: string | null;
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

const choices = [
  ...PORTRAITS.map((key) => ({ key, label: strings.profile.avatar.portraits[key] })),
  ...CREW.map((key, index) => ({ key, label: strings.profile.avatar.option(index + 1) })),
  { key: null, label: strings.profile.avatar.initials },
];

/** Built-in avatar grid plus an initials choice. A roving tabindex keeps one
 *  option tabbable; Up/Down follow the responsive grid's resolved tracks. */
export function AvatarPicker({ value, displayName, onSelect, disabled }: AvatarPickerProps) {
  const selected = isAvatarKey(value) ? value : null;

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
    const current = buttons.findIndex((button) => button === document.activeElement);
    if (current < 0) return;
    event.preventDefault();
    let next = current;
    const grid = getComputedStyle(event.currentTarget);
    const rtl = grid.direction === "rtl";
    const columns = grid.gridTemplateColumns.split(" ").length;
    if (event.key === (rtl ? "ArrowLeft" : "ArrowRight")) next = Math.min(buttons.length - 1, current + 1);
    else if (event.key === (rtl ? "ArrowRight" : "ArrowLeft")) next = Math.max(0, current - 1);
    else if (event.key === "ArrowDown") next = Math.min(buttons.length - 1, current + columns);
    else if (event.key === "ArrowUp") next = Math.max(0, current - columns);
    else if (event.key === "Home") next = 0;
    else if (event.key === "End") next = buttons.length - 1;
    buttons[next]?.focus();
  }

  return (
    <div
      role="radiogroup"
      tabIndex={-1}
      aria-label={strings.profile.avatar.title}
      onKeyDown={onKeyDown}
      className="grid max-h-72 w-full grid-cols-[repeat(auto-fit,minmax(4rem,1fr))] gap-2 overflow-y-auto p-1"
    >
      {choices.map(({ key, label }) => (
        <button
          key={key ?? "initials"}
          type="button"
          role="radio"
          aria-checked={selected === key}
          aria-label={label}
          title={label}
          tabIndex={selected === key ? 0 : -1}
          disabled={disabled}
          onClick={() => onSelect(key)}
          className={cn(
            "aspect-square w-full overflow-hidden rounded-full border text-sm font-medium",
            selected === key
              ? "border-accent-sea-glass ring-2 ring-accent-sea-glass/40"
              : "border-outline-variant hover:border-outline-variant",
            disabled && "opacity-50",
          )}
        >
          {key === null ? initialsOf(displayName) : (
            <img
              src={avatarSrc(key)}
              alt=""
              loading="lazy"
              decoding="async"
              width={80}
              height={80}
              className="h-full w-full object-cover"
            />
          )}
        </button>
      ))}
    </div>
  );
}
