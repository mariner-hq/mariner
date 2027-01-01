import { client } from "@/lib/client";
import { clientSessionId } from "@/features/player/lib/client-session";

interface Reader {
  itemId: string;
  audioIndex?: number;
  sessionId?: string;
}

// The server caps concurrent producers at 64. If more stale responses
// accumulate during one unresolved mint, leave older ambiguous ids to
// server cleanup. Guessing which producer won can detach a playing tab.
const MAX_DEFERRED = 64;

function tabReaders(clientId: string) {
  let current: Reader | undefined;
  const deferred = new Map<string, Reader>();

  function drain() {
    for (const [id, reader] of deferred) {
      // These fields participate in producer identity. The requested start
      // does not suffice: different anchors can clamp to the same window.
      if (current && !current.sessionId && current.itemId === reader.itemId &&
          current.audioIndex === reader.audioIndex) continue;
      deferred.delete(id);
      if (id === current?.sessionId) continue;
      void client.streaming.hls.deleteById.delete(
        id, { client_session_id: clientId }, { keepalive: true },
      ).catch(() => {
        // The server also reaps abandoned readers if the network is down.
      });
    }
    if (deferred.size > MAX_DEFERRED) {
      const oldest = deferred.keys().next();
      if (!oldest.done) deferred.delete(oldest.value);
    }
  }

  return (itemId: string, audioIndex?: number) => {
    if (current?.sessionId) deferred.set(current.sessionId, current);
    const reader: Reader = { itemId, audioIndex };
    current = reader;
    drain();
    return {
      clientId,
      release() {
        if (current !== reader) return;
        current = undefined;
        if (reader.sessionId) deferred.set(reader.sessionId, reader);
        drain();
      },
      accept(sessionId: string) {
        reader.sessionId = sessionId;
        if (current !== reader) deferred.set(sessionId, reader);
        drain();
      },
    };
  };
}

// Ownership outlives a provider remount, including when storage is disabled.
let claim: ReturnType<typeof tabReaders> | undefined;
export function claimHlsReader(itemId: string, audioIndex?: number) {
  claim ??= tabReaders(clientSessionId());
  return claim(itemId, audioIndex);
}
