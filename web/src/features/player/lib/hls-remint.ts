/** Detect a fatal fragment network error for which the player should re-mint at
 *  the requested content position, mirroring a far-seek re-anchor. The server
 *  returns a uniform 404 for both expiry and disk-budget eviction, so the client
 *  can only treat any fragment 404 as a re-mint candidate; the attempt cap makes
 *  the over-broad match safe when the segment is genuinely gone. */
export interface HlsFragmentError {
  type?: string;
  fatal?: boolean;
  response?: { code?: number } | null;
  frag?: { start?: number } | null;
}

export function isEvictedFragmentError(data: HlsFragmentError): boolean {
  return (
    data.fatal === true &&
    data.type === "networkError" &&
    data.response?.code === 404 &&
    typeof data.frag?.start === "number"
  );
}

export function hlsRemintTarget(windowStartSeconds: number, fragStart: number): number {
  return Math.max(0, windowStartSeconds + fragStart);
}
