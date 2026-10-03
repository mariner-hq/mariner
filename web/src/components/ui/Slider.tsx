import { cn } from "@/lib/utils";

export interface SliderProps {
  value: number;
  onValueChange: (value: number) => void;
  min?: number;
  max?: number;
  step?: number;
  /** Accessible name — required so the slider is never an anonymous control. */
  label: string;
  disabled?: boolean;
  className?: string;
}

/** Range slider — volume and percentage preferences (design-system.md §9).
 *  Domain-agnostic per ADR-060. */
export function Slider({
  value,
  onValueChange,
  min = 0,
  max = 100,
  step = 1,
  label,
  disabled,
  className,
}: SliderProps) {
  return (
    <input
      type="range"
      aria-label={label}
      min={min}
      max={max}
      step={step}
      value={value}
      disabled={disabled}
      onChange={(event) => onValueChange(Number(event.target.value))}
      className={cn(
        "h-2 w-full cursor-pointer appearance-none rounded-full bg-surface-container-high accent-accent-sea-glass",
        disabled && "cursor-not-allowed opacity-50",
        className,
      )}
    />
  );
}
