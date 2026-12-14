import { Button } from "@/components/ui/Button";
import { SecretInput } from "@/components/ui/SecretInput";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";
import type { ProviderValidationState } from "../lib/provider-validation";

export interface ProviderKeyControlProps {
  id: string;
  label: string;
  value: string;
  onChange: (value: string) => void;
  isSet?: boolean;
  state: ProviderValidationState;
  onTest: () => void;
  className?: string;
}

function ProviderKeyStatus({ state }: { state: ProviderValidationState }) {
  if (state.status === "valid") {
    return (
      <p role="status" className="text-xs text-accent-sea-glass">
        {strings.providers.valid}
      </p>
    );
  }
  if (state.status === "unverified") {
    return (
      <p role="status" className="text-xs text-warning">
        {strings.providers.unverified}
      </p>
    );
  }
  if (state.status === "invalid") {
    return (
      <p role="alert" className="text-xs text-error">
        {strings.providers.invalid(state.message)}
      </p>
    );
  }
  if (state.status === "error") {
    return (
      <p role="alert" className="text-xs text-error">
        {strings.providers.testFailed(state.message)}
      </p>
    );
  }
  return null;
}

/** Masked provider credential input with an inline Test button and the
 *  explicit valid / unverified / invalid result. Presentational only; the
 *  owning screen supplies the state and the test handler. */
export function ProviderKeyControl({
  id,
  label,
  value,
  onChange,
  isSet = false,
  state,
  onTest,
  className,
}: ProviderKeyControlProps) {
  const testing = state.status === "testing";
  return (
    <div className={cn("space-y-1.5", className)}>
      <div className="flex items-center gap-2">
        <SecretInput
          id={id}
          aria-label={label}
          value={value}
          onChange={onChange}
          isSet={isSet}
          className="min-w-0 flex-1"
        />
        <Button
          type="button"
          variant="outline"
          size="sm"
          onClick={onTest}
          disabled={value.trim() === "" || testing}
          aria-label={strings.providers.testKeyFor(label)}
        >
          {testing ? strings.providers.testing : strings.providers.testKey}
        </Button>
      </div>
      <ProviderKeyStatus state={state} />
    </div>
  );
}
