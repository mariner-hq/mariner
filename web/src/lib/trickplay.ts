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

/** Parsed frames are cached per manifest object (WeakMap — the reference
 *  only changes when the query refetches, ~5 min staleTime), so the seek
 *  bar's hot per-render path is O(1) index math instead of re-validating
 *  and re-allocating every frame on every hover/tick. */
const parsedFramesCache = new WeakMap<TrickplayManifest, TrickplayFrame[]>();

/** The frame covering `seconds`, clamped to the last valid frame. Returns null
 *  when the manifest carries no usable frames or the interval is invalid. */
export function trickplayFrameAt(manifest: TrickplayManifest, seconds: number): TrickplayFrame | null {
  let frames = parsedFramesCache.get(manifest);
  if (!frames) {
    frames = parseTrickplayFrames(manifest.frames);
    parsedFramesCache.set(manifest, frames);
  }
  if (frames.length === 0 || manifest.interval_seconds <= 0) return null;
  const index = Math.min(Math.floor(seconds / manifest.interval_seconds), frames.length - 1);
  return frames[Math.max(0, index)] ?? null;
}

/** The sprite-sheet geometry the seek preview needs, validated (finite and
 *  positive) at the trust boundary — a corrupt manifest must degrade to a
 *  time-only preview, never NaN/Infinity pixel arithmetic (ADR-057). */
export interface TrickplayGeometry {
  thumbWidth: number;
  thumbHeight: number;
  tileColumns: number;
  tileRows: number;
}

export function trickplayPreviewGeometry(manifest: TrickplayManifest): TrickplayGeometry | null {
  const { thumb_width: w, thumb_height: h, tile_columns: cols, tile_rows: rows } = manifest;
  if (
    typeof w !== "number" ||
    typeof h !== "number" ||
    typeof cols !== "number" ||
    typeof rows !== "number" ||
    !Number.isFinite(w) ||
    !Number.isFinite(h) ||
    !Number.isFinite(cols) ||
    !Number.isFinite(rows) ||
    w <= 0 ||
    h <= 0 ||
    cols <= 0 ||
    rows <= 0
  ) {
    return null;
  }
  return { thumbWidth: w, thumbHeight: h, tileColumns: cols, tileRows: rows };
}
