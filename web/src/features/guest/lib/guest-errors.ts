import { isApiError } from "@/lib/api";

/** Why a guest page can't show its content. Distinct backend codes (Phase 1)
 *  map to distinct copy so a revoked link never reads as merely expired. */
export type GuestInvalidReason = "expired" | "revoked" | "notFound";

/** Classify a guest request error. Unknown/other errors fall back to
 *  `notFound` (the generic "this link doesn't work" state) — for a page whose
 *  whole job is the link, that's the honest default. */
export function guestInvalidReason(error: unknown): GuestInvalidReason {
  if (isApiError(error)) {
    if (error.code === "share_token_expired") return "expired";
    if (error.code === "share_token_revoked") return "revoked";
  }
  return "notFound";
}

/** Like [`guestInvalidReason`], but only for a *token* rejection: returns null
 *  for network/server errors and anything else that isn't one of the three
 *  invalid-token codes. The player uses this so a transient stream failure is
 *  reported as a playback error, never fabricated into "link revoked". */
export function tokenInvalidReason(error: unknown): GuestInvalidReason | null {
  if (!isApiError(error)) return null;
  if (error.code === "share_token_expired") return "expired";
  if (error.code === "share_token_revoked") return "revoked";
  if (error.code === "share_token_invalid") return "notFound";
  return null;
}

