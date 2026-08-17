import type { components } from "@/types/api";

export type TrickplayManifest = components["schemas"]["TrickplayManifestResponse"];

/** A validated per-frame entry from the trickplay manifest. */
export interface TrickplayFrame {
  /** Seconds into the item this frame was sampled at. */
  t: number;
  /** Left offset of the frame within the sprite sheet, in px. */
  x: number;
  /** Top offset of the frame within the sprite sheet, in px. */
  y: number;
}

/** The manifest's `frames` field is untyped JSON (`unknown` in the generated
 *  client — the spec describes `[{ t, x, y }, ...]`). Validate at the trust
 *  boundary (ADR-057) instead of casting: a malformed row is dropped, never
 *  rendered as a broken thumbnail. */
export function parseTrickplayFrames(frames: unknown): TrickplayFrame[] {
  if (!Array.isArray(frames)) return [];
  const result: TrickplayFrame[] = [];
  for (const entry of frames) {
    if (typeof entry !== "object" || entry === null) continue;
    const { t, x, y } = entry as Record<string, unknown>;
    if (
      typeof t === "number" &&
      typeof x === "number" &&
      typeof y === "number" &&
      Number.isFinite(t) &&
      Number.isFinite(x) &&
      Number.isFinite(y)
    ) {
      result.push({ t, x, y });
    }
  }
  return result;
}

/** The frame covering `seconds`, clamped to the last valid frame. Returns null
 *  when the manifest carries no usable frames or the interval is invalid. */
export function trickplayFrameAt(manifest: TrickplayManifest, seconds: number): TrickplayFrame | null {
  const frames = parseTrickplayFrames(manifest.frames);
  if (frames.length === 0 || manifest.interval_seconds <= 0) return null;
  const index = Math.min(Math.floor(seconds / manifest.interval_seconds), frames.length - 1);
  return frames[Math.max(0, index)] ?? null;
}
