import { useRef } from "react";
import { cn } from "@/lib/utils";

export interface PinInputProps {
  length?: number;
  value: string;
  onChange: (value: string) => void;
  label: string;
  error?: boolean;
  autoFocus?: boolean;
}

/** PIN entry — large centered dots, error + lockout states (§9). */
export function PinInput({ length = 6, value, onChange, label, error, autoFocus }: PinInputProps) {
  const inputRef = useRef<HTMLInputElement>(null);
  // Clamp in render too — a parent can pass an over-long value that bypasses
  // onChange (initial state), which would otherwise overflow the dots.
  const normalized = value.slice(0, length);
  const chars = normalized.padEnd(length, " ").split("");

  return (
    <div>
      <button
        type="button"
        aria-label={label}
        className={cn(
          "flex justify-center gap-2 rounded-xl border p-4 focus-visible:outline-none",
          error
            ? "border-error bg-error-container/30"
            : "border-outline-variant bg-surface-container focus-visible:border-accent-sea-glass",
        )}
        onClick={() => inputRef.current?.focus()}
      >
        {chars.map((char, index) => (
          <span
            key={index}
            aria-hidden="true"
            className={cn(
              "flex h-10 w-8 items-center justify-center rounded-md border text-lg font-semibold",
              char !== " " || index === normalized.length
                ? "border-accent-sea-glass/40 text-on-surface"
                : "border-outline-variant text-on-surface-variant",
            )}
          >
            {char === " " ? "" : "•"}
          </span>
        ))}
      </button>
      <input
        ref={inputRef}
        type="password"
        inputMode="numeric"
        autoFocus={autoFocus}
        value={normalized}
        onChange={(event) => onChange(event.target.value.replace(/\D/g, "").slice(0, length))}
        className="sr-only"
        aria-label={label}
        aria-invalid={error || undefined}
      />
    </div>
  );
}
