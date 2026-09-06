import { useEffect, useRef } from "react";
import { useParams, useSearch } from "@tanstack/react-router";
import { usePlayer } from "@/features/player/hooks/use-player";

/**
 * Player route controller. The playback engine (video element, HLS session,
 * chrome) lives in `PlayerProvider` at the auth-guard level — this page only
 * tells the provider which item to play and when the page is left. That lets
 * the mini-player keep playing after navigating away, and lets the resume
 * choice be made before the server starts transcoding.
 *
 * `?party=` enters watch-together mode (MAR-049): the provider attaches to
 * the party's shared HLS session instead of minting its own. The party id is
 * threaded here (the route's search param) and passed to the provider with
 * the item, so a refresh directly onto `?party=` restores the same room.
 */
export function PlayerPage() {
  const { id } = useParams({ from: "/auth-guard/player/$id" });
  const { party } = useSearch({ from: "/auth-guard/player/$id" });
  const { actions } = usePlayer();

  // The context value changes identity on every state update; the lifecycle
  // effect must only re-run on id changes, so reach the actions through a
  // ref (same pattern as use-player-shortcuts' handlersRef).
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
