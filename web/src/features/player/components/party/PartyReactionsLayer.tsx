import { useEffect, useRef, useState } from "react";

import { usePartyChat } from "@/features/party/hooks/use-party-chat";
import {
  PARTY_REACTION_MAX_VISIBLE,
  PARTY_REACTION_VISIBLE_MS,
} from "@/features/party/lib/party-constants";

/**
 * The Google-Meet-style fly-over reaction layer (party player stage): when a
 * room member sends a reaction, its emoji briefly floats over the picture —
 * bottom-center, pointer-transparent, no sound, no layout shift — then fades.
 *
 * The reaction ALSO lands as a chat line ("Noura reacted ❤️"): this layer is
 * the garnish, the feed is the record (accessible, persisted in the ring,
 * backfilled). Only reactions that arrive AFTER this component mounts animate
 * — pre-existing history is seeded silent, so a mid-room mount never replays
 * the room's backlog. `prefers-reduced-motion` disables the layer entirely
 * (the chat line still carries the reaction).
 */
export function PartyReactionsLayer({ partyId }: { partyId: string }) {
  const { messages } = usePartyChat(partyId);
  const [reactions, setReactions] = useState<{ id: number; emoji: string }[]>([]);
  const [animate, setAnimate] = useState(true);
  // Only messages strictly NEWER than the last seen id spawn — seeded to the
  // newest message present at MOUNT so history never replays (and the first
  // reaction after an empty mount still animates).
  const lastSeenRef = useRef(-1);
  // Pending expiry timers keyed by nothing — a fired timer removes itself, so
  // the set only ever holds live timers (gauntlet N6: a long watch session
  // must not grow an array of stale handles).
  const timersRef = useRef(new Set<ReturnType<typeof setTimeout>>());

  // Per-room snapshot: on mount AND whenever the room changes (a same-
  // instance party switch re-keys the hooks without remounting), absorb the
  // current history — only reactions that arrive from then on animate, so a
  // switch never replays the new room's backlog. Declared before the spawn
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
    // Each batch expires on its own timer (a burst keeps every item the same
    // lifetime; a cap drops the oldest visually — the chat lines remain).
    const timer = setTimeout(() => {
      timersRef.current.delete(timer);
      setReactions((current) => current.filter((r) => !spawnedIds.has(r.id)));
    }, PARTY_REACTION_VISIBLE_MS);
    timersRef.current.add(timer);
  }, [messages]);

  // Clear pending expiry timers on unmount (the room/player is gone).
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
