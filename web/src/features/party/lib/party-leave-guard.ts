/** History actions that move the SPA between routes. Mirrors the
 *  tanstack-history literal union (not re-exported from the router). */
export type PartyTraversalAction = "PUSH" | "REPLACE" | "FORWARD" | "BACK" | "GO";

/** The navigation target the blocker hands the guard for an in-app
 *  PUSH/REPLACE — the subset the pure rule needs. The router's parsed
 *  location is reduced to this by the caller. */
export interface PartyNextLocation {
  pathname: string;
  /** The `party` search param of the target URL (null when absent). */
  partyId: string | null;
}

/**
 * Pure guard for the party-leave blocker (MAR-049): only a BACK/FORWARD
 * traversal out of the LIVE full player is held behind the leave confirm.
 * App-initiated PUSH/REPLACE navigations never go through here (the chrome
 * exits and the mini-player close run their own confirm; PiP is not a leave),
 * and a confirmed leave's own navigation (`leaveHandled`) passes freely.
 * Pure and exported because the memory history used in tests bypasses
 * popstate, so the integration layer cannot exercise the predicate.
 */
export function shouldBlockPartyTraversal({
  action,
  partyActive,
  partyLive,
  isMini,
  leaveHandled,
}: {
  action: PartyTraversalAction;
  partyActive: boolean;
  partyLive: boolean;
  isMini: boolean;
  leaveHandled: boolean;
}): boolean {
  if (leaveHandled) return false;
  if (action !== "BACK" && action !== "FORWARD") return false;
  return partyActive && partyLive && !isMini;
}

/**
 * Lobby counterpart of [`shouldBlockPartyTraversal`]: an exit out of the
 * PRE-LIVE lobby while the caller holds an armed seat would silently drop
 * them from the party (the others keep waiting). EVERY exit is held — the
 * browser BACK/FORWARD traversal and the app's own PUSH/REPLACE links (nav
 * rail, logo, another party's row) alike — except the room's own live
 * auto-punt into its player URL (`/player/{item}?party={this id}`), which is
 * the room's own transition rather than a departure, and a confirmed leave's
 * own navigation (`leaveHandled`). The already-LIVE lobby hub is deliberately
 * NOT guarded: its seat is never armed (presence means watching), so leaving
 * the hub is plain navigation and only the labeled Leave button departs.
 * Pure and exported because the memory history used in tests bypasses
 * popstate, so the integration layer cannot exercise the predicate.
 */
export function shouldBlockPartyLobbyTraversal({
  action,
  armedInLobby,
  leaveHandled,
  partyId,
  next = null,
}: {
  action: PartyTraversalAction;
  armedInLobby: boolean;
  leaveHandled: boolean;
  /** The current room's id — an in-app PUSH into THIS room's player is the
   *  only link navigation that may pass while armed. */
  partyId: string;
  /** The in-app PUSH/REPLACE target; null for BACK/FORWARD/GO (those always
   *  block when armed — no location nuance). */
  next?: PartyNextLocation | null;
}): boolean {
  if (leaveHandled) return false;
  if (!armedInLobby) return false;
  if (action === "PUSH" || action === "REPLACE") {
    if (next != null) {
      const staying =
        // The room's own live auto-punt into its player URL.
        (next.pathname.startsWith("/player/") && next.partyId === partyId) ||
        // The nav indicator's row for THIS room — re-navigating to the lobby
        // the caller is already on is staying, never a departure.
        next.pathname === `/party/${partyId}`;
      if (staying) return false;
    }
    return true;
  }
  return true;
}
