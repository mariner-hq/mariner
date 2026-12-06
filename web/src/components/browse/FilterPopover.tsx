import type { ReactNode } from "react";
import { Info, SlidersHorizontal, X } from "lucide-react";
import { Popover } from "@/components/ui/Popover";
import { Tooltip } from "@/components/ui/Tooltip";
import { TOOLBAR_CONTROL_CLASSES } from "@/components/browse/browse-options";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/** The shared filter-button shell used by browse and Media Health. */
export function FilterPopover({
  activeCount,
  children,
  contentClassName,
}: {
  activeCount: number;
  children: ReactNode;
  contentClassName?: string;
}) {
  return (
    <Popover
      label={strings.browse.filtersTitle}
      align="right"
      trigger={
        <span
          className={cn(
            TOOLBAR_CONTROL_CLASSES,
            activeCount > 0 &&
              "border-accent-sea-glass/60 bg-accent-sea-glass/10 text-accent-sea-glass",
          )}
        >
          <SlidersHorizontal className="h-4 w-4" aria-hidden="true" />
          {strings.browse.filters}
          {activeCount > 0 && (
            <span className="rounded-full bg-accent-sea-glass/20 px-1.5 text-label-sm">
              {activeCount}
            </span>
          )}
        </span>
      }
      contentClassName={contentClassName}
    >
      {children}
    </Popover>
  );
}

export function FilterGroup({
  label,
  hint,
  children,
}: {
  label: string;
  hint?: string;
  children: ReactNode;
}) {
  return (
    <fieldset>
      <legend className="mb-2 flex items-center gap-1 text-label-md uppercase tracking-wider text-on-surface-variant">
        {label}
        {hint && (
          <Tooltip content={hint}>
            <button
              type="button"
              aria-label={hint}
              className="text-on-surface-variant transition-colors hover:text-on-surface"
            >
              <Info className="h-3.5 w-3.5" aria-hidden="true" />
            </button>
          </Tooltip>
        )}
      </legend>
      <div className="flex flex-wrap gap-1.5">{children}</div>
    </fieldset>
  );
}

export function ToggleChip({
  active,
  onClick,
  ariaLabel,
  children,
}: {
  active: boolean;
  onClick: () => void;
  ariaLabel?: string;
  children: ReactNode;
}) {
  return (
    <button
      type="button"
      aria-pressed={active}
      aria-label={ariaLabel}
      onClick={onClick}
      className={cn(
        "rounded-full border px-2.5 py-1 text-label-md transition-colors",
        active
          ? "border-accent-sea-glass bg-accent-sea-glass/15 text-accent-sea-glass"
          : "border-outline-variant text-on-surface-variant hover:text-on-surface",
      )}
    >
      {children}
    </button>
  );
}

export function FilterChip({
  label,
  removeLabel,
  onRemove,
}: {
  label: string;
  removeLabel: string;
  onRemove: () => void;
}) {
  return (
    <span className="inline-flex items-center gap-1 rounded-full border border-outline-variant bg-surface-container px-3 py-1 text-label-md text-on-surface">
      {label}
      <button
        type="button"
        aria-label={removeLabel}
        onClick={onRemove}
        className="rounded-full p-0.5 text-on-surface-variant transition-colors hover:text-error"
      >
        <X className="h-3.5 w-3.5" aria-hidden="true" />
      </button>
    </span>
  );
}
