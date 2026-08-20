/**
 * A stable per-tab identity, persisted in sessionStorage so a refresh in the
 * same tab keeps it. The server uses it to tell "the same tab re-opening"
 * (replace its HLS session — quick back/forward) from "a new tab or device"
 * (keep both sessions, subject to the configured concurrency cap). Phone/TV
 * apps will send their own stable device ids here later.
 */
export function clientSessionId(): string {
  const KEY = "mariner.player.client-id";
  try {
    const existing = window.sessionStorage.getItem(KEY);
    if (existing) return existing;
    const id = crypto.randomUUID();
    window.sessionStorage.setItem(KEY, id);
    return id;
  } catch {
    // sessionStorage unavailable (privacy mode) or randomUUID missing — a
    // fresh per-load id still isolates this tab. (Not stable across reloads,
    // unlike the sessionStorage path — documented, never a security boundary:
    // the server only uses it to tag the same user's sessions.)
    return Math.random().toString(36).slice(2);
  }
}
