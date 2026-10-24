/** Rewrite a DTO artwork URL (e.g. `/api/v1/items/{id}/images/poster`, which
 *  is session-gated) onto the token-scoped guest image route. Non-api URLs
 *  (already guest-relative or remote) pass through unchanged. */
export function guestArtUrl(token: string, url: string | null | undefined): string | null {
  if (!url) return null;
  const prefix = "/api/v1/";
  if (!url.startsWith(prefix)) return url;
  return `${prefix}share/${encodeURIComponent(token)}/${url.slice(prefix.length)}`;
}

/** Rewrite the poster/backdrop fields of an artwork-bearing DTO. */
export function withGuestArt<
  T extends { poster_url?: string | null; backdrop_url?: string | null },
>(token: string, entity: T): T {
  return {
    ...entity,
    poster_url: guestArtUrl(token, entity.poster_url),
    backdrop_url: guestArtUrl(token, entity.backdrop_url),
  };
}
