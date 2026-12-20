import { Button } from "@/components/ui/Button";
import { SecretInput } from "@/components/ui/SecretInput";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";
import type { ProviderValidationState } from "../lib/provider-validation";

export interface ProviderKeyControlProps {
  id: string;
  label: string;
  labelledBy: string;
  value: string;
  onChange: (value: string) => void;
  isSet?: boolean;
  state: ProviderValidationState;
  onTest: () => void;
  errorMessage?: string;
  /** Optional informational hint, e.g. that saving overrides an env/file key. */
  hint?: string;
  /** Show the Clear control for a stored secret; defaults to true. */
  allowClear?: boolean;
  /** Disable the input and Test button, e.g. while settings load. */
  disabled?: boolean;
  /** Override the stored/unset placeholder, e.g. for a checking state. */
  placeholder?: string;
  /** Optional id of an external source badge to include in aria-describedby. */
  sourceId?: string;
  /** Recorded outcome of the stored key from the settings snapshot. */
  storedStatus?: "valid" | "unverified" | "rejected";
  className?: string;
}

function ProviderKeyStatus({
  id,
  state,
}: {
  id: string;
  state: ProviderValidationState;
}) {
  if (state.status === "valid") {
    return (
      <p id={id} role="status" className="text-xs text-accent-sea-glass">
        {strings.providers.valid}
      </p>
    );
  }
  if (state.status === "unverified") {
    return (
      <p id={id} role="status" className="text-xs text-warning">
        {strings.providers.unverified}
      </p>
    );
  }
  if (state.status === "invalid") {
    return (
      <p id={id} role="alert" className="text-xs text-error">
        {strings.providers.invalid(state.message)}
      </p>
    );
  }
  if (state.status === "error") {
    return (
      <p id={id} role="alert" className="text-xs text-error">
        {strings.providers.testFailed(state.message)}
      </p>
    );
  }
  return null;
}

function hasStatus(state: ProviderValidationState): boolean {
  return (
    state.status === "valid" ||
    state.status === "unverified" ||
    state.status === "invalid" ||
    state.status === "error"
  );
}

/** Masked provider credential input with an inline Test button and the
 *  explicit valid / unverified / invalid result. Presentational only; the
 *  owning screen supplies the state and the test handler. */
export function ProviderKeyControl({
  id,
  label,
  labelledBy,
  value,
  onChange,
  isSet = false,
  state,
  onTest,
  errorMessage,
  hint,
  allowClear,
  disabled = false,
  placeholder,
  sourceId,
  storedStatus,
  className,
}: ProviderKeyControlProps) {
  const testing = state.status === "testing";
  const statusId = `${id}-status`;
  const errorId = `${id}-error`;
  const storedId = `${id}-stored`;
  const hintId = `${id}-hint`;
  const storedNotice =
    storedStatus === "rejected"
      ? { role: "alert" as const, tone: "text-error", text: strings.providers.storedRejected }
      : storedStatus === "unverified"
        ? { role: "status" as const, tone: "text-warning", text: strings.providers.storedUnverified }
        : null;
  const describedBy = [
    sourceId !== undefined ? sourceId : null,
    hint !== undefined ? hintId : null,
    errorMessage !== undefined ? errorId : null,
    storedNotice !== null ? storedId : null,
    hasStatus(state) ? statusId : null,
  ]
    .filter((id): id is string => id !== null)
    .join(" ");
  const invalid =
    errorMessage !== undefined ||
    storedStatus === "rejected" ||
    state.status === "invalid" ||
    state.status === "error";
  return (
    <div className={cn("space-y-1.5", className)}>
      <div className="flex items-center gap-2">
        <SecretInput
          id={id}
          aria-labelledby={labelledBy}
          aria-describedby={describedBy === "" ? undefined : describedBy}
          aria-invalid={invalid ? true : undefined}
          value={value}
          onChange={onChange}
          isSet={isSet}
          allowClear={allowClear}
          disabled={disabled}
          placeholder={placeholder}
          className="min-w-0 flex-1"
        />
        <Button
          type="button"
          variant="outline"
          size="sm"
          onClick={onTest}
          disabled={disabled || value.trim() === "" || testing}
          aria-label={strings.providers.testKeyFor(label)}
        >
          {testing ? strings.providers.testing : strings.providers.testKey}
        </Button>
      </div>
      {hint !== undefined && (
        <p id={hintId} className="text-xs text-on-surface-variant">
          {hint}
        </p>
      )}
      {storedNotice !== null && (
        <p id={storedId} role={storedNotice.role} className={`text-xs ${storedNotice.tone}`}>
          {storedNotice.text}
        </p>
      )}
      <ProviderKeyStatus id={statusId} state={state} />
      {errorMessage !== undefined && (
        <p id={errorId} role="alert" className="text-xs text-error">
          {errorMessage}
        </p>
      )}
    </div>
  );
}
