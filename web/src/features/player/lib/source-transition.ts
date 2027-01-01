import type { PlaybackMode } from "@/features/player/lib/direct-play";

type Restore = (position: number, play: boolean) => void;

/** One player element. While load() discards the old media clock, the
 * absolute target and viewer intent stay authoritative for saves and seeks. */
export class SourceTransition {
  private target: number | null = null;
  private seek: number | null = null;
  private play = false;
  private restore: Restore | null = null;
  private generation = 0;

  get position() { return this.target; }
  get nativeSeek() { return this.seek; }
  get wantsPlay() { return this.play; }
  get switching() { return this.restore !== null; }

  cancel() {
    this.generation++;
    this.restore = null;
    this.target = null;
    this.arm(false);
  }

  arm(play: boolean, nativeSeek: number | null = null) {
    this.play = play;
    this.seek = nativeSeek;
  }

  requestPlay(play: boolean) {
    this.play = play;
  }

  hold(position: number) {
    this.target = position;
  }

  pending(mode: PlaybackMode) {
    return this.target !== null && (mode === "hls" || this.seek !== null);
  }

  togglePending(mode: PlaybackMode) {
    if (!this.pending(mode)) return null;
    this.play = !this.play;
    return this.play;
  }

  retarget(mode: PlaybackMode, position: number) {
    if (this.target === null || (mode !== "hls" && mode !== "remux")) return false;
    this.target = position;
    return true;
  }

  begin(mode: PlaybackMode, position: number, play: boolean, restore?: Restore) {
    this.generation++;
    // Consecutive choices roll back to the last playable source.
    this.restore ??= restore ?? null;
    this.target = position;
    this.arm(play, mode === "direct" ? position : mode === "remux" ? 0 : null);
  }

  rollback() {
    if (!this.restore || this.target === null) return false;
    const restore = this.restore;
    this.restore = null;
    this.generation++;
    restore(this.target, this.play);
    return true;
  }

  nativeReady() {
    const result = { seek: this.seek, play: this.play };
    if (this.seek !== null) this.target = null;
    this.restore = null;
    // Native canplay repeats on stalls; only consume autoplay once.
    this.arm(false);
    return result;
  }

  hlsAttachment(windowStart: number) {
    const generation = this.generation;
    const position = this.target;
    const offset = position === null ? 0 : Math.max(0, position - windowStart);
    return {
      offset,
      recovering: position !== null,
      waitForMedia: this.switching || offset > 0,
      ready: () => {
        if (generation !== this.generation || position !== this.target) return null;
        this.restore = null;
        this.target = null;
        return this.play;
      },
    };
  }
}
