/** Numeric setting kinds — the payload conversion and the empty-draft guard
 *  both key off this set. */
export const NUMERIC_KINDS = ["u64", "u32", "u8", "usize"] as const;

/** The value as an editable string — the source of truth for inputs/selects. */
export function valueString(value: unknown): string {
  if (typeof value === "string") return value;
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  return "";
}

/** The payload sent to `PUT /settings/{key}` — numbers become JSON numbers. */
export function payloadValue(kind: string, draft: unknown): unknown {
  if (kind === "bool") return draft;
  if (NUMERIC_KINDS.some((numeric) => numeric === kind)) return Number(valueString(draft));
  return valueString(draft);
}
