import type { PartySeat } from "@/features/party/lib/party-types";

/** A seat is present when its stream is connected or it is the caller's own;
 *  the server learns of the caller's connection only after the stream opens. */
export function isSeatPresent(
  seat: Pick<PartySeat, "user_id" | "connected">,
  myUserId: string,
): boolean {
  return seat.connected || seat.user_id === myUserId;
}

/** Present-seat ready tally for the pre-live Start gate: a departed seat must
 *  neither block Start nor fake a satisfied gate while its grace runs. */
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
