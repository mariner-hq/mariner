import { useEffect, useRef } from "react";
import { useParams, useSearch } from "@tanstack/react-router";
import { usePlayer } from "@/features/player/hooks/use-player";

/**
 * Playback engine lives in `PlayerProvider` at the auth-guard level, so the
 * mini-player keeps playing after navigating away. `?party=` attaches to the
 * shared HLS session, so a refresh directly onto `?party=` restores the room.
 */
export function PlayerPage() {
  const { id } = useParams({ from: "/auth-guard/player/$id" });
  const { party } = useSearch({ from: "/auth-guard/player/$id" });
  const { actions } = usePlayer();

  // The context value changes identity on every state update; the lifecycle
  // effect must only re-run on id changes, so reach actions through a ref.
  const actionsRef = useRef(actions);
  useEffect(() => {
    actionsRef.current = actions;
  });

  useEffect(() => {
    actionsRef.current.open(id);
    if (party) {
      actionsRef.current.openParty(id, party);
    }
    return () => actionsRef.current.leave();
  }, [id, party]);

  return null;
}
