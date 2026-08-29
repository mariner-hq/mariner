import { useEffect, useRef } from "react";
import type { components } from "@/types/api";
import { remuxStreamUrl } from "@/features/player/lib/direct-play";

type TechnicalSummaryResponse = components["schemas"]["TechnicalSummaryResponse"];

interface RemuxFinalizeParams {
  /** Active while a remux session is in its growing phase. */
  active: boolean;
  itemId: string;
  summary: TechnicalSummaryResponse | null;
  startSeconds: number | null;
  /** Called whenever the remux is detected finalized. `wasGrowing` is true
   *  only for a real growing → finalized transition (a cache-hit play's first
   *  poll is already finalized). The provider re-enables seeking either way;
   *  it swaps the video `src` only when `wasGrowing` (the src was the growing
   *  stream, and only a reload picks up the Range-able file). */
  onFinalize: (wasGrowing: boolean) => void;
}

/** How often the player polls HEAD for the remux completion marker. The job
 *  takes ~1–1.5 min; a HEAD per 2 s is trivial load. */
const FINALIZE_POLL_MS = 2_000;

/** The server's serve-mode header value for a transcode FALLBACK under a
 *  remux request — protocol-identical to a growing remux (chunked 200,
 *  `Accept-Ranges: none`) but never finalizing. The poll stops on this
 *  signal instead of running forever with the seek bar disabled (M3). */
const SERVE_MODE_TRANSCODE = "transcode";

/** Max polls before giving up (~3 min at the 2 s cadence — a job takes
 *  ~1–1.5 min). On exhaustion the poll stops and the provider treats the
 *  stream as finalized for UI purposes (seek enabled) without swapping src
 *  (forty-five-fc: unbounded client-side polling loop). */
const MAX_FINALIZE_POLLS = 90;

/**
 * Detects when a growing remux (Direct Stream, WI-5 v2) becomes finalized.
 *
 * The server serves a growing remux as a chunked 200 (`Accept-Ranges: none`)
 * and flips the SAME URL to full Range + real Content-Length the moment the
 * job's `.done` marker appears. This hook polls HEAD on the remux URL and
 * reports the finalized state — with `wasGrowing` so the provider can tell a
 * real transition (needs a src swap) from a cache-hit play (already playing
 * the finalized file; only seeking needs re-enabling).
 */
export function useRemuxFinalizePoll({
  active,
  itemId,
  summary,
  startSeconds,
  onFinalize,
}: RemuxFinalizeParams) {
  const onFinalizeRef = useRef(onFinalize);
  onFinalizeRef.current = onFinalize;
  /** Whether a poll saw the growing state — only a real transition needs the
   *  src swap; a cache-hit play never grew. */
  const seenGrowingRef = useRef(false);

  useEffect(() => {
    if (!active || itemId.length === 0 || startSeconds === null) return;
    seenGrowingRef.current = false;
    let polls = 0;

    const url = remuxStreamUrl(itemId, summary, startSeconds);
    const controller = new AbortController();
    // Read through a function so the closures can't be narrowed away: the
    // cleanup may have run (unmount mid-poll) and the async IIFE below is
    // immediately invoked, so TS would narrow a bare `let cancelled = false`
    // to `false` inside it (same pattern as use-playback-attach's isDisposed).
    let cancelled = false;
    const isCancelled = () => cancelled;
    let timer: ReturnType<typeof setTimeout> | undefined;

    const schedule = () => {
      if (cancelled) return;
      timer = setTimeout(poll, FINALIZE_POLL_MS);
    };

    const poll = () => {
      if (cancelled) return;
      void (async () => {
        try {
          const res = await fetch(url, {
            method: "HEAD",
            cache: "no-store",
            signal: controller.signal,
          });
          if (isCancelled()) return;
          if (res.ok && res.headers.get("accept-ranges") === "bytes") {
            // Finalized: the file is Range-able now.
            onFinalizeRef.current(seenGrowingRef.current);
            return; // stop polling (finalized, or was never growing)
          }
          // A transcode fallback (the `.failed` tombstone or a container the
          // server refused) never finalizes — stop polling and treat the
          // stream as finalized for UI purposes (seek enabled, no src swap).
          if (res.headers.get("x-mariner-serve-mode") === SERVE_MODE_TRANSCODE) {
            onFinalizeRef.current(false);
            return;
          }
          // Growing (or a transient error) — keep polling, bounded.
          seenGrowingRef.current = true;
          polls += 1;
          if (polls >= MAX_FINALIZE_POLLS) {
            onFinalizeRef.current(false);
            return;
          }
        } catch {
          // Abort on unmount is expected; network blips keep polling.
        }
        schedule();
      })();
    };

    // The first poll races the video element's GET (which spawns the job) —
    // a short initial delay lets that GET go first so the poll tracks the
    // job it will actually follow.
    timer = setTimeout(poll, FINALIZE_POLL_MS / 2);
    return () => {
      cancelled = true;
      clearTimeout(timer);
      controller.abort();
    };
  }, [active, itemId, summary, startSeconds]);
}
