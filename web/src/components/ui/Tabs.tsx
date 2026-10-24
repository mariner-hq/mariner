import { useRef, type KeyboardEvent } from "react";
import { cn } from "@/lib/utils";

export interface TabItem<T extends string = string> {
  id: T;
  label: string;
  count?: number;
}

/** Tab bar — seasons, quality, settings sections (§9). Controlled; the page
 *  owns `value` and renders the content below. WAI-ARIA tabs pattern: roving
 *  tabindex, Arrow/Home/End move selection and focus together. */
export function Tabs<T extends string>({
  tabs,
  value,
  onValueChange,
  className,
}: {
  tabs: readonly TabItem<T>[];
  value: T;
  onValueChange: (id: T) => void;
  className?: string;
}) {
  const tablistRef = useRef<HTMLDivElement>(null);

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    const ids = tabs.map((tab) => tab.id);
    const index = ids.indexOf(value);
    if (index === -1) return;
    let next = index;
    switch (event.key) {
      case "ArrowRight":
        next = (index + 1) % ids.length;
        break;
      case "ArrowLeft":
        next = (index - 1 + ids.length) % ids.length;
        break;
      case "Home":
        next = 0;
        break;
      case "End":
        next = ids.length - 1;
        break;
      default:
        return;
    }
    event.preventDefault();
    onValueChange(ids[next]);
    // Move focus with the selection (roving tabindex).
    tablistRef.current?.querySelectorAll<HTMLButtonElement>("[role='tab']")[next]?.focus();
  }

  return (
    <div
      ref={tablistRef}
      role="tablist"
      tabIndex={0}
      onKeyDown={onKeyDown}
      className={cn("flex gap-1 border-b border-outline-variant/30", className)}
    >
      {tabs.map((tab) => {
        const active = tab.id === value;
        return (
          <button
            key={tab.id}
            type="button"
            role="tab"
            aria-selected={active}
            tabIndex={active ? 0 : -1}
            onClick={() => onValueChange(tab.id)}
            className={cn(
              "-mb-px flex items-center gap-2 border-b-2 px-4 py-2.5 text-sm font-medium transition-colors",
              active
                ? "border-accent-sea-glass text-on-surface"
                : "border-transparent text-on-surface-variant hover:text-on-surface",
            )}
          >
            {tab.label}
            {typeof tab.count === "number" && (
              <span className="rounded-full bg-surface-container-high px-1.5 py-0.5 text-xs text-on-surface-variant">
                {tab.count}
              </span>
            )}
          </button>
        );
      })}
    </div>
  );
}
