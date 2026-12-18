/** Detect the server's uniform 404 for a segment that was evicted by the HLS
 *  disk budget. hls.js surfaces a failed fragment as a fatal network error
 *  carrying the fragment's media start; the player re-mints at that content
 *  position, mirroring a far-seek re-anchor. */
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
