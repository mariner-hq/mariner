import { useEffect, useRef } from "react";
import type { components } from "@/types/api";
import { remuxStreamUrl } from "@/features/player/lib/direct-play";

type TechnicalSummaryResponse = components["schemas"]["TechnicalSummaryResponse"];

interface RemuxFinalizeParams {
  audioIndex?: number;
  /** Active while a remux session is in its growing phase. */
  active: boolean;
  itemId: string;
  summary: TechnicalSummaryResponse | null;
  startSeconds: number | null;
  /** Called whenever the remux is detected finalized. `wasGrowing` is true only for a real
   *  growing → finalized transition (a cache-hit play's first poll is already finalized); the
   *  provider re-enables seeking either way but swaps `src` only then — the src was the growing
   *  stream, and only a reload picks up the Range-able file. */
  onFinalize: (wasGrowing: boolean) => void;
}

/** How often HEAD is polled for the remux completion marker; a job takes ~1–1.5 min, so a HEAD per 2 s is trivial. */
const FINALIZE_POLL_MS = 2_000;

/** Serve-mode header for a transcode FALLBACK under a remux request — chunked 200 and
 *  `Accept-Ranges: none` like a growing remux, but it never finalizes, so the poll stops on it
 *  instead of running forever with the seek bar disabled. */
const SERVE_MODE_TRANSCODE = "transcode";

/** ~3 min at the 2 s cadence (a job takes ~1–1.5 min). On exhaustion the poll stops and the
 *  provider treats the stream as finalized for the UI (seek enabled) without swapping src. */
const MAX_FINALIZE_POLLS = 90;

/** Polls HEAD on the remux URL: the server flips the SAME URL from a chunked 200
 *  (`Accept-Ranges: none`) to full Range + real Content-Length once the job's `.done` marker
 *  appears. Reports `wasGrowing` so the provider can tell a real transition from a cache hit. */
export function useRemuxFinalizePoll({
  audioIndex,
  active,
  itemId,
  summary,
  startSeconds,
  onFinalize,
}: RemuxFinalizeParams) {
  const onFinalizeRef = useRef(onFinalize);
  onFinalizeRef.current = onFinalize;
  /** Whether a poll saw the growing state — only a real transition needs the src swap. */
  const seenGrowingRef = useRef(false);

  useEffect(() => {
    if (!active || itemId.length === 0 || startSeconds === null) return;
    seenGrowingRef.current = false;
    let polls = 0;

    const url = remuxStreamUrl(itemId, summary, startSeconds, audioIndex);
    const controller = new AbortController();
    // Read through a function so TS can't narrow `cancelled` to `false` inside the
    // immediately-invoked async IIFE below (same pattern as use-playback-attach's isDisposed).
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
            onFinalizeRef.current(seenGrowingRef.current);
            return; // stop polling (finalized, or was never growing)
          }
          // A transcode fallback (the `.failed` tombstone or a container the server refused)
          // never finalizes — treat it as finalized for the UI (seek enabled, no src swap).
          if (res.headers.get("x-mariner-serve-mode") === SERVE_MODE_TRANSCODE) {
            onFinalizeRef.current(false);
            return;
          }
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

    // The first poll races the video element's GET (which spawns the job) — the short
    // initial delay lets that GET go first so the poll tracks the job it will actually follow.
    timer = setTimeout(poll, FINALIZE_POLL_MS / 2);
    return () => {
      cancelled = true;
      clearTimeout(timer);
      controller.abort();
    };
  }, [active, itemId, summary, startSeconds, audioIndex]);
}
