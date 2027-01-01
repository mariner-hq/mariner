/** HLS session warm-up. The server spawns ffmpeg lazily and the master
 *  playlist appears only once the first segment is encoded; hls.js treats a 404
 *  manifest as fatal and never retries, so the player polls the URL first —
 *  which also refreshes the session's idle timer server-side. */

import { client } from "@/lib/client";

/** How long to keep polling for a playlist — a 4K source on a slow CPU can
 *  take a while to emit its first segment. */
export const MANIFEST_READY_TIMEOUT_MS = 120_000;

/** Delay between readiness polls. The master can land just after the server's
 *  2 s startup wait, and each poll is a cheap file-exists check. */
export const MANIFEST_READY_POLL_MS = 250;

/** Poll the session's playlist until it responds 200, the deadline passes, or
 *  the signal aborts. A session-auth failure redirects to login via the shared
 *  session-expiry middleware, like every other API call. */
export async function waitForManifestReady(
  sessionId: string,
  path: string,
  options: { timeoutMs?: number; pollMs?: number; signal?: AbortSignal; onManifest?: (text: string) => void } = {},
): Promise<boolean> {
  const timeoutMs = options.timeoutMs ?? MANIFEST_READY_TIMEOUT_MS;
  const pollMs = options.pollMs ?? MANIFEST_READY_POLL_MS;
  const deadline = Date.now() + timeoutMs;
  const timeout = AbortSignal.timeout(timeoutMs);
  const signal = options.signal ? AbortSignal.any([options.signal, timeout]) : timeout;

  const aborted = () => signal.aborted;
  while (!aborted()) {
    try {
      // parseAs text — an m3u8 is text, not JSON. The endpoint declares no error
      // schema for text bodies, so readiness is judged by the HTTP status.
      const res = await client.streaming.hls.path.get(sessionId, path, {
        cache: "no-store",
        signal,
        parseAs: "text",
      });
      if (res.response.ok) {
        if (aborted() || Date.now() > deadline) return false;
        if (typeof res.data === "string") options.onManifest?.(res.data);
        return true;
      }
      // Auth failures can't be fixed by polling — give up early (the shared
      // session-expiry middleware also redirects to login).
      const status = res.response.status;
      if (status === 401 || status === 403) return false;
    } catch {
      // Aborted or a transient network failure — keep polling until the
      // deadline; the signal is re-checked at the top of the loop.
    }
    if (aborted() || Date.now() >= deadline) return false;
    await sleep(Math.min(pollMs, deadline - Date.now()), signal);
  }
  return false;
}

function sleep(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve) => {
    // Detach on the normal path too: a 250 ms cadence can queue hundreds of
    // abort listeners over the 120 s deadline, and they are never used again.
    const onAbort = () => {
      clearTimeout(timer);
      resolve();
    };
    const timer = setTimeout(() => {
      signal?.removeEventListener("abort", onAbort);
      resolve();
    }, ms);
    signal?.addEventListener("abort", onAbort, { once: true });
  });
}
