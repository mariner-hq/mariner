/**
 * Stable per-tab identity persisted in sessionStorage, so a same-tab refresh keeps
 * it: the server replaces that tab's HLS session but keeps a different tab's.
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
    // sessionStorage unavailable (privacy mode) or randomUUID missing: a fresh
    // per-load id still isolates this tab. Not a security boundary.
    return Math.random().toString(36).slice(2);
  }
}
