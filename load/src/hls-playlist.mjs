/**
 * Minimal HLS playlist parsing — just the URI lines.
 *
 * Mariner writes standard `master.m3u8` → `{tier}/playlist.m3u8` →
 * `{tier}/segment_NNN.ts` playlists, so resolving every non-comment line is
 * enough. No tags are interpreted; the harness only needs the next hop.
 */

/**
 * @param {string} text playlist body
 * @param {string} playlistUrl absolute URL the body was fetched from
 * @returns {string[]} absolute URIs in playlist order
 */
export function playlistUris(text, playlistUrl) {
  if (!text) return [];
  const urls = [];
  for (const raw of text.split(/\r?\n/)) {
    const line = raw.trim();
    if (line === '' || line.startsWith('#')) continue;
    try {
      urls.push(new URL(line, playlistUrl).toString());
    } catch {
      // A malformed URI is not worth aborting a load run over; skip it.
    }
  }
  return urls;
}

/**
 * Keep only playlist hops (variant/media playlists).
 * @param {string[]} urls
 */
export function playlistChildren(urls) {
  return urls.filter((url) => /\.m3u8(?:[?#]|$)/i.test(url));
}

/**
 * Keep only media segment hops.
 * @param {string[]} urls
 */
export function segmentChildren(urls) {
  return urls.filter((url) => /\.(?:ts|m4s)(?:[?#]|$)/i.test(url));
}
