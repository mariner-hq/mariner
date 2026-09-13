import type { PartySeat } from "@/features/party/lib/party-types";

/** A seat is PRESENT when its room stream is connected OR it is the caller's
 *  own (they are on the page). The server only learns of the caller's
 *  connection after the page's stream opens, so a pre-connect snapshot must
 *  not read the caller as away. */
export function isSeatPresent(
  seat: Pick<PartySeat, "user_id" | "connected">,
  myUserId: string,
): boolean {
  return seat.connected || seat.user_id === myUserId;
}

/** Present-seat ready tally for the pre-live Start gate: Start needs ≥ 2
 *  PRESENT seats and every present seat ready. A departed seat must neither
 *  block Start nor fake a satisfied gate while the disconnect grace runs. */
export function readyGate(
  seats: readonly Pick<PartySeat, "user_id" | "connected" | "ready">[],
  myUserId: string,
): { presentCount: number; readyCount: number } {
  const present = seats.filter((seat) => isSeatPresent(seat, myUserId));
  return {
    presentCount: present.length,
    readyCount: present.filter((seat) => seat.ready).length,
  };
}
