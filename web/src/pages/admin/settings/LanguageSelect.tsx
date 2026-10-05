import { useMemo, useState } from "react";
import { Check, ChevronDown } from "lucide-react";

import { Input } from "@/components/ui/Input";
import { Popover } from "@/components/ui/Popover";
import { displayLanguage, languageFlag } from "@/lib/format";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";

/** Common languages offered in the picker (ISO 639-1 codes). */
const COMMON_LANGUAGES = [
  "en", "fr", "de", "es", "it", "pt", "nl", "ru", "uk", "pl", "cs", "sk",
  "hu", "ro", "bg", "el", "tr", "ar", "he", "fa", "hi", "bn", "ur", "ta",
  "te", "zh", "ja", "ko", "th", "vi", "id", "ms", "sv", "no", "da", "fi",
  "is", "et", "lv", "lt", "sr", "hr", "sl", "cy",
] as const;

export interface LanguageSelectProps {
  id: string;
  value: string[];
  onChange: (codes: string[]) => void;
  "aria-label": string;
  className?: string;
}

/**
 * Multi-select language picker: a dropdown of common languages (flag + name +
 * code) so users pick a code instead of typing "arabic". The stored value is
 * the ISO 639-1 code list.
 */
export function LanguageSelect({ id, value, onChange, className, ...rest }: LanguageSelectProps) {
  const [query, setQuery] = useState("");
  const ariaLabel = rest["aria-label"];

  const options = useMemo(() => {
    const q = query.trim().toLowerCase();
    return COMMON_LANGUAGES.map((code) => ({
      code,
      name: displayLanguage(code) ?? code,
    })).filter(
      (option) =>
        q === "" ||
        option.name.toLowerCase().includes(q) ||
        option.code.includes(q),
    );
  }, [query]);

  const toggle = (code: string) => {
    onChange(value.includes(code) ? value.filter((c) => c !== code) : [...value, code]);
  };

  const summary =
    value.length === 0
      ? strings.settings.languageAny
      : value.map((code) => displayLanguage(code) ?? code).join(", ");

  return (
    <Popover
      label={ariaLabel}
      align="right"
      contentClassName="w-72 p-2"
      className={className}
      trigger={
        <span
          id={id}
          className="flex w-56 items-center justify-between gap-2 rounded-md border border-outline-variant bg-background px-3 py-2 text-sm text-on-surface"
        >
          <span className="truncate">{summary}</span>
          <ChevronDown className="h-4 w-4 shrink-0 text-on-surface-variant" aria-hidden="true" />
        </span>
      }
    >
      <Input
        aria-label={strings.settings.languageSearch}
        placeholder={strings.settings.languageSearch}
        value={query}
        onChange={(event) => setQuery(event.target.value)}
      />
      <ul className="mt-2 max-h-64 overflow-y-auto">
        {options.map((option) => {
          const selected = value.includes(option.code);
          return (
            <li key={option.code}>
              <button
                type="button"
                onClick={() => toggle(option.code)}
                aria-pressed={selected}
                className={cn(
                  "flex w-full items-center gap-2 rounded px-2 py-1.5 text-left text-sm transition-colors",
                  selected
                    ? "bg-secondary-container text-on-secondary-container"
                    : "text-on-surface hover:bg-surface-container",
                )}
              >
                <span aria-hidden="true">{languageFlag(option.code)}</span>
                <span className="flex-1 truncate">{option.name}</span>
                <span className="text-xs text-on-surface-variant">{option.code}</span>
                {selected && <Check className="h-4 w-4 shrink-0" aria-hidden="true" />}
              </button>
            </li>
          );
        })}
      </ul>
    </Popover>
  );
}
