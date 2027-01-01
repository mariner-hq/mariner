import { client } from "@/lib/client";
import { clientSessionId } from "@/features/player/lib/client-session";

// One solo reader per tab. Two overlapping starts can return the same
// producer id, even across a provider remount. Wait for the newer start
// to identify its producer before detaching an obsolete response.
interface Reader {
  sessionId?: string;
}

let current: Reader | undefined;
let tabId: string | undefined;
const obsolete = new Set<string>();

function drain() {
  if (current && !current.sessionId) return;
  for (const id of obsolete) {
    if (id !== current?.sessionId) {
      void client.streaming.hls.deleteById.delete(
        id, { client_session_id: tabId }, { keepalive: true },
      ).catch(() => {
        // The server also reaps abandoned readers if the network is down.
      });
    }
  }
  obsolete.clear();
}

export function claimHlsReader() {
  if (current?.sessionId) obsolete.add(current.sessionId);
  const reader: Reader = {};
  current = reader;
  tabId ??= clientSessionId();
  function release() {
    if (current !== reader) return;
    current = undefined;
    if (reader.sessionId) obsolete.add(reader.sessionId);
    drain();
  }
  return {
    clientId: tabId,
    release,
    accept(sessionId: string) {
      reader.sessionId = sessionId;
      if (current !== reader) obsolete.add(sessionId);
      drain();
    },
  };
}
