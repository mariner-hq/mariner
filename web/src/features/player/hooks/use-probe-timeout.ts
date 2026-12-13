import { useEffect, useState } from "react";

import { PROBE_POLL_WINDOW_MS } from "@/hooks/use-items";

/** True once a pending probe outlives the poll window; resets per item. */
export function useProbeTimeout(pending: boolean, itemId: string): boolean {
  const [timedOut, setTimedOut] = useState(false);

  useEffect(() => {
    setTimedOut(false);
    if (!pending) return;
    const timer = window.setTimeout(() => setTimedOut(true), PROBE_POLL_WINDOW_MS);
    return () => window.clearTimeout(timer);
  }, [itemId, pending]);

  return timedOut;
}
