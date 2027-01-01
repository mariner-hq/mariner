import type { HlsConfig, LoaderCallbacks, LoaderConfiguration, LoaderContext } from "hls.js";

/** Reuse the readiness response once, for this attachment's master only.
 * Preserve its real URL for relative playlists. Subsequent loads (including
 * retries) go through the engine's normal loader and authorization checks. */
export function readyPlaylistLoader(
  Loader: HlsConfig["loader"],
  url: string,
  text: string,
  signal: AbortSignal,
) {
  const master = new URL(url, document.baseURI).href;
  let available = true;
  return class extends Loader {
    override load(context: LoaderContext, config: LoaderConfiguration, callbacks: LoaderCallbacks<LoaderContext>) {
      if (!available || context.type !== "manifest" || new URL(context.url, document.baseURI).href !== master) {
        super.load(context, config, callbacks);
        return;
      }
      available = false;
      this.context = context;
      this.stats.loading.start = performance.now();
      queueMicrotask(() => {
        if (signal.aborted || this.stats.aborted || this.context !== context) return;
        const now = performance.now();
        this.stats.loading.first = now;
        this.stats.loading.end = now;
        this.stats.loaded = this.stats.total = new TextEncoder().encode(text).length;
        callbacks.onSuccess({ url: master, data: text, code: 200 }, this.stats, context, null);
      });
    }
  };
}
