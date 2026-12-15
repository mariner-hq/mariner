import { useCallback, useRef, useState } from "react";

interface MusicQueue {
  trackIds: readonly string[];
  index: number;
  resume: boolean;
}

/** Queue transitions are synchronous so repeat end events and rapid Next presses
 * cannot advance a stale cursor. React state is the presentation snapshot. */
export function useMusicQueue(openTrack: (id: string) => void) {
  const [queue, setQueue] = useState<MusicQueue | null>(null);
  const current = useRef<MusicQueue | null>(null);

  const start = useCallback((trackIds: readonly string[], index: number, resume = false) => {
    const id = trackIds[index];
    if (!id) return;
    const next = { trackIds, index, resume };
    current.current = next;
    setQueue(next);
    openTrack(id);
  }, [openTrack]);

  const clear = useCallback(() => {
    current.current = null;
    setQueue(null);
  }, []);

  const step = useCallback((direction: -1 | 1, endedId?: string) => {
    const active = current.current;
    if (!active || (endedId !== undefined && active.trackIds[active.index] !== endedId)) return false;
    const index = active.index + direction;
    if (index < 0 || index >= active.trackIds.length) return false;
    start(active.trackIds, index);
    return true;
  }, [start]);

  return { queue, start, step, clear };
}
