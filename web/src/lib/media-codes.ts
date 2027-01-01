import { displayLanguage, displayRegion } from "@/lib/format";
import { countries, languageAliases } from "@/lib/iso-codes";

/** Match stream tags without modifying the original metadata. */
export function languageCode(input?: string | null): string {
  const tag = input?.trim().toLowerCase() ?? "";
  const base = tag.split(/[-_]/)[0] ?? "";
  return languageAliases.get(base) ?? base;
}

function options(codes: string[], display: (code: string) => string | null) {
  return codes.map((value) => ({ value, label: display(value) ?? value }))
    .sort((a, b) => a.label.localeCompare(b.label));
}

export const languageOptions = options([...new Set(languageAliases.values())], displayLanguage);
export const countryOptions = options(countries, displayRegion);
