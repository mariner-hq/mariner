/** Numeric setting kinds — the payload conversion and the empty-draft guard
 *  both key off this set. */
export const NUMERIC_KINDS = ["u64", "u32", "u8", "usize", "bytes"] as const;

/** Bytes → a compact GiB string for the settings input (binary GiB). */
export function bytesToGib(value: string): string {
  const bytes = Number(value);
  if (!Number.isFinite(bytes)) return "0";
  const gib = bytes / 1024 ** 3;
  return String(Number(gib.toFixed(2)));
}

/** GiB input → the raw byte value the registry stores. */
export function gibToBytes(value: string): string {
  const gib = Number(value);
  if (!Number.isFinite(gib) || gib < 0) return "0";
  return String(Math.round(gib * 1024 ** 3));
}

/** String-list kinds — the payload conversion joins/splits on commas. */
const STRING_LIST_KINDS = ["stringlist", "languagelist"] as const;

/** The value as an editable string — the source of truth for inputs/selects.
 *  String lists render as comma-separated text (WI-6's
 *  `hls.audio_passthrough_codecs`). */
export function valueString(value: unknown): string {
  if (typeof value === "string") return value;
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  if (Array.isArray(value)) return value.join(", ");
  return "";
}

/** The payload sent to `PUT /settings/{key}` — numbers become JSON numbers,
 *  string lists become JSON arrays (the registry's `StringList` kind). */
export function payloadValue(kind: string, draft: unknown): unknown {
  if (kind === "bool") return draft;
  if (NUMERIC_KINDS.some((numeric) => numeric === kind)) return Number(valueString(draft));
  if (STRING_LIST_KINDS.some((list) => list === kind)) {
    return valueString(draft)
      .split(",")
      .map((part) => part.trim())
      .filter((part) => part.length > 0);
  }
  return valueString(draft);
}
