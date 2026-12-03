import { useEffect, useRef, useState } from "react";

import { usePartyChat } from "@/features/party/hooks/use-party-chat";
import {
  PARTY_REACTION_MAX_VISIBLE,
  PARTY_REACTION_VISIBLE_MS,
} from "@/features/party/lib/party-constants";

/** Meet-style fly-over for party reactions; the chat line is the record, this is garnish.
 *  Only reactions arriving after mount animate, so a mid-room mount never replays the backlog. */
export function PartyReactionsLayer({ partyId }: { partyId: string }) {
  const { messages } = usePartyChat(partyId);
  const [reactions, setReactions] = useState<{ id: number; emoji: string }[]>([]);
  const [animate, setAnimate] = useState(true);
  // Only messages strictly NEWER than the last seen id spawn — seeded to the newest
  // message at MOUNT so history never replays (and the first reaction after an empty mount still animates).
  const lastSeenRef = useRef(-1);
  // Pending expiry timers; a fired timer removes itself, so a long watch session never accrues stale handles.
  const timersRef = useRef(new Set<ReturnType<typeof setTimeout>>());

  // Per-room snapshot: on mount AND on room change (a same-instance party switch re-keys
  // the hooks without remounting) absorb the current history. Declared before the spawn
  // effect so both run in the same commit with the seed already applied.
  const partyIdRef = useRef<string | null>(null);
  useEffect(() => {
    if (partyIdRef.current === partyId) return;
    partyIdRef.current = partyId;
    lastSeenRef.current = messages.length > 0 ? messages[messages.length - 1].id : -1;
  }, [partyId, messages]);

  // Respect reduced motion: no fly layer (the reaction chat line remains).
  useEffect(() => {
    // jsdom (and some embedders) lack matchMedia — animate by default there.
    if (typeof window.matchMedia !== "function") return;
    const media = window.matchMedia("(prefers-reduced-motion: reduce)");
    const update = () => setAnimate(!media.matches);
    update();
    media.addEventListener("change", update);
    return () => media.removeEventListener("change", update);
  }, []);

  useEffect(() => {
    if (messages.length === 0) return;
    const fresh = messages.filter((m) => m.kind === "reaction" && m.id > lastSeenRef.current);
    if (fresh.length === 0) return;
    lastSeenRef.current = messages[messages.length - 1].id;
    const spawned = fresh.map((m) => ({ id: m.id, emoji: m.body }));
    const spawnedIds = new Set(spawned.map((s) => s.id));
    setReactions((current) => [...current, ...spawned].slice(-PARTY_REACTION_MAX_VISIBLE));
    // Each batch expires on its own timer (a burst keeps every item the same lifetime;
    // the cap drops the oldest visually — the chat lines remain).
    const timer = setTimeout(() => {
      timersRef.current.delete(timer);
      setReactions((current) => current.filter((r) => !spawnedIds.has(r.id)));
    }, PARTY_REACTION_VISIBLE_MS);
    timersRef.current.add(timer);
  }, [messages]);

  useEffect(() => {
    const timers = timersRef.current;
    return () => {
      for (const timer of timers) clearTimeout(timer);
      timers.clear();
    };
  }, []);

  if (!animate || reactions.length === 0) return null;

  return (
    <div
      aria-hidden="true"
      className="pointer-events-none absolute inset-x-0 bottom-24 z-10 flex items-end justify-center gap-3"
    >
      {reactions.map((reaction) => (
        <span key={reaction.id} className="party-reaction-float text-3xl drop-shadow-lg">
          {reaction.emoji}
        </span>
      ))}
    </div>
  );
}
