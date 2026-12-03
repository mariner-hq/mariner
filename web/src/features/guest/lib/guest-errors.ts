import { isApiError } from "@/lib/api";

/** Why a guest page can't show its content; each backend code gets distinct copy so revoked never reads as expired. */
export type GuestInvalidReason = "expired" | "revoked" | "notFound";

/** Unknown errors fall back to `notFound` — the honest default for a page whose whole job is the link. */
export function guestInvalidReason(error: unknown): GuestInvalidReason {
  if (isApiError(error)) {
    if (error.code === "share_token_expired") return "expired";
    if (error.code === "share_token_revoked") return "revoked";
  }
  return "notFound";
}

/** Null unless the error carries one of the three invalid-token codes, so a transient stream failure is never reported as "link revoked". */
export function tokenInvalidReason(error: unknown): GuestInvalidReason | null {
  if (!isApiError(error)) return null;
  if (error.code === "share_token_expired") return "expired";
  if (error.code === "share_token_revoked") return "revoked";
  if (error.code === "share_token_invalid") return "notFound";
  return null;
}

