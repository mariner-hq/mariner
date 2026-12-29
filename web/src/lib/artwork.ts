/** Compose cache revisions and size only for authenticated kind routes.
 * Guest, signed, external and manually selected variant URLs stay intact. */
export function artworkResolver(revision: number) {
  return (src: string, thumbnail = false) => {
    if (/^\/api\/v1\/(items|shows|seasons)\/[\w-]+\/images\/(poster|backdrop|still)$/.test(src)) {
      return `${src}?art=${revision}${thumbnail ? "&size=thumb" : ""}`;
    }
    if (thumbnail && /^\/api\/v1\/people\/[\w-]+\/images\/headshot$/.test(src)) {
      return `${src}?size=thumb`;
    }
    return src;
  };
}
