import { isApiError } from "@/lib/api";

/** Why a guest page can't show its content. Distinct backend codes (Phase 1)
 *  map to distinct copy so a revoked link never reads as merely expired. */
export type GuestInvalidReason = "expired" | "revoked" | "notFound";

/** Classify a guest request error. Unknown/other errors fall back to
 *  `notFound` (the generic "this link doesn't work" state). */
export function guestInvalidReason(error: unknown): GuestInvalidReason {
  if (isApiError(error)) {
    if (error.code === "share_token_expired") return "expired";
    if (error.code === "share_token_revoked") return "revoked";
  }
  return "notFound";
}
