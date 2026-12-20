import { useState } from "react";
import { Check, Copy, Eye, EyeOff } from "lucide-react";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

export interface SecretInputProps {
  id: string;
  /** Draft value; empty until the user types — secrets are never echoed. */
  value: string;
  onChange: (value: string) => void;
  "aria-label"?: string;
  "aria-labelledby"?: string;
  "aria-describedby"?: string;
  "aria-invalid"?: boolean;
  /** A secret is already stored server-side (shows a masked "set" hint). */
  isSet?: boolean;
  /** Show the Clear control when a stored secret exists and the draft is empty.
   *  Defaults to true; surfaces that cannot clear a stored key (the setup
   *  wizard) hide it instead of offering a no-op control. */
  allowClear?: boolean;
  /** Disable the input and its action buttons, e.g. while server state loads. */
  disabled?: boolean;
  /** Override the stored/unset placeholder, e.g. for a checking or error state. */
  placeholder?: string;
  className?: string;
}

/** Masked secret field with an inline show/hide toggle and copy button. The API
 *  never sends the stored value back: `isSet` drives the placeholder. */
export function SecretInput({
  id,
  value,
  onChange,
  isSet = false,
  allowClear = true,
  disabled = false,
  placeholder,
  className,
  ...rest
}: SecretInputProps) {
  const [visible, setVisible] = useState(false);
  const [copied, setCopied] = useState(false);
  const {
    "aria-label": ariaLabel,
    "aria-labelledby": ariaLabelledBy,
    "aria-describedby": ariaDescribedBy,
    "aria-invalid": ariaInvalid,
  } = rest;

  const copy = () => {
    if (value.length === 0) return;
    void navigator.clipboard
      .writeText(value)
      .then(() => {
        setCopied(true);
        window.setTimeout(() => setCopied(false), 1500);
      })
      .catch(() => {
        // Clipboard unavailable (insecure context) — no-op.
      });
  };

  return (
    <div
      className={cn(
        "flex items-center gap-1 rounded-md border border-outline-variant bg-background ps-3 pe-1 focus-within:ring-1 focus-within:ring-ring",
        className,
      )}
    >
      <input
        id={id}
        aria-label={ariaLabel}
        aria-labelledby={ariaLabelledBy}
        aria-describedby={ariaDescribedBy}
        aria-invalid={ariaInvalid}
        type={visible ? "text" : "password"}
        value={value}
        onChange={(event) => onChange(event.target.value)}
        placeholder={
          placeholder ??
          (isSet ? strings.settings.secretSetPlaceholder : strings.settings.secretUnsetPlaceholder)
        }
        disabled={disabled}
        autoComplete="off"
        autoCorrect="off"
        autoCapitalize="off"
        spellCheck={false}
        className="min-w-0 flex-1 bg-transparent py-2 text-sm text-on-surface outline-none placeholder:text-on-surface-variant"
      />
      {isSet && allowClear && value.length === 0 && (
        <button
          type="button"
          aria-label={strings.settings.secretClear}
          title={strings.settings.secretClear}
          onClick={() => onChange("")}
          disabled={disabled}
          className="rounded px-1.5 py-1 text-xs font-medium text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface disabled:opacity-40"
        >
          {strings.settings.secretClear}
        </button>
      )}
      <button
        type="button"
        aria-label={visible ? strings.settings.secretHide : strings.settings.secretShow}
        title={visible ? strings.settings.secretHide : strings.settings.secretShow}
        onClick={() => setVisible((v) => !v)}
        disabled={disabled}
        className="rounded p-1.5 text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface disabled:opacity-40"
      >
        {visible ? (
          <EyeOff className="h-4 w-4" aria-hidden="true" />
        ) : (
          <Eye className="h-4 w-4" aria-hidden="true" />
        )}
      </button>
      <button
        type="button"
        aria-label={copied ? strings.settings.secretCopied : strings.settings.secretCopy}
        title={copied ? strings.settings.secretCopied : strings.settings.secretCopy}
        onClick={copy}
        disabled={disabled || value.length === 0}
        className="rounded p-1.5 text-on-surface-variant transition-colors hover:bg-surface-container hover:text-on-surface disabled:opacity-40"
      >
        {copied ? (
          <Check className="h-4 w-4 text-accent-sea-glass" aria-hidden="true" />
        ) : (
          <Copy className="h-4 w-4" aria-hidden="true" />
        )}
      </button>
    </div>
  );
}
