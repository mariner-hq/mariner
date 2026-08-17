/**
 * HLS session warm-up helper.
 *
 * The server spawns ffmpeg lazily per session and the master playlist only
 * appears once the first segment has been encoded — a slow software
 * transcode can take tens of seconds. hls.js treats a 404 manifest load as
 * a fatal error it will not retry (4xx responses are never retried), so the
 * player polls the URL itself before handing it to hls.js. Each poll also
 * refreshes the session's idle timer server-side, keeping a warming session
 * alive.
 */

/** How long to keep polling for a playlist before giving up. Generous: a
 *  4K source on a slow CPU can take a while to emit its first segment. */
export const MANIFEST_READY_TIMEOUT_MS = 120_000;

/** Delay between readiness polls. */
export const MANIFEST_READY_POLL_MS = 2_000;

/**
 * Poll `url` (HEAD) until it responds 200, the deadline passes, or the
 * signal aborts. Returns `true` when the playlist is servable.
 *
 * 401/403 abort early — polling cannot fix an authentication failure.
 */
export async function waitForManifestReady(
  url: string,
  options: { timeoutMs?: number; pollMs?: number; signal?: AbortSignal } = {},
): Promise<boolean> {
  const timeoutMs = options.timeoutMs ?? MANIFEST_READY_TIMEOUT_MS;
  const pollMs = options.pollMs ?? MANIFEST_READY_POLL_MS;
  const deadline = Date.now() + timeoutMs;

  while (!options.signal?.aborted) {
    try {
      const res = await fetch(url, { method: "HEAD", cache: "no-store", signal: options.signal });
      if (res.ok) return true;
      if (res.status === 401 || res.status === 403) return false;
    } catch {
      // Aborted or a transient network failure — keep polling until the
      // deadline; the signal is re-checked at the top of the loop.
    }
    if (options.signal?.aborted || Date.now() >= deadline) return false;
    await sleep(pollMs, options.signal);
  }
  return false;
}

function sleep(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve) => {
    const timer = setTimeout(resolve, ms);
    signal?.addEventListener(
      "abort",
      () => {
        clearTimeout(timer);
        resolve();
      },
      { once: true },
    );
  });
}
