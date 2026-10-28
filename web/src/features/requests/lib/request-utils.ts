import { isApiError } from "@/lib/api";
import { strings } from "@/lib/strings";

/** The four request statuses. */
export type RequestStatus = "pending" | "added" | "declined" | "exists";
export type RequestSource = "provider" | "manual";
export type RequestAction = "added" | "declined" | "exists";

/** Client-side input bounds mirroring the service (validation, not a quota). */
export const REQUEST_TITLE_MAX = 500;
export const REQUEST_DESCRIPTION_MAX = 4000;
export const REQUEST_NOTE_MAX = 1000;

export type RequestBadgeVariant =
  | "muted"
  | "accent"
  | "warning"
  | "outline"
  | "destructive"
  | "default";

/** Human-readable status label for both surfaces. Unknown values fall back to
 *  the raw server token so a future status is never blank. */
export function requestStatusLabel(status: string): string {
  switch (status) {
    case "pending":
      return strings.requests.statusPending;
    case "added":
      return strings.requests.statusAdded;
    case "declined":
      return strings.requests.statusDeclined;
    case "exists":
      return strings.requests.statusExists;
    default:
      return status;
  }
}

export function requestStatusVariant(status: string): RequestBadgeVariant {
  switch (status) {
    case "pending":
      return "warning";
    case "added":
      return "accent";
    case "exists":
      return "outline";
    case "declined":
    default:
      return "muted";
  }
}

export function requestSourceLabel(source: string): string {
  return source === "manual" ? strings.requests.sourceManual : strings.requests.sourceProvider;
}

/** Movie / TV label for provider rows; manual rows have no type. */
export function mediaTypeLabel(mediaType: string | null | undefined): string | null {
  if (mediaType === "movie") return strings.requests.mediaTypeLabels.movie;
  if (mediaType === "tv") return strings.requests.mediaTypeLabels.tv;
  return mediaType ?? null;
}

/** True when the error means the provider path is unavailable, so the dialog
 *  should offer the manual fallback. Empty search results are data (`[]`),
 *  never this path. */
export function isProviderUnavailable(error: unknown): boolean {
  if (!isApiError(error)) return true;
  return (
    error.code === "service_unavailable" ||
    error.code === "bad_gateway" ||
    error.code === "too_many_requests" ||
    error.code === "internal_server_error"
  );
}

/** Copy for a provider search/preview/create failure. */
export function providerErrorCopy(error: unknown): string {
  if (!isApiError(error)) return strings.requests.providerError;
  switch (error.code) {
    case "service_unavailable":
      return strings.requests.providerNotConfigured;
    case "too_many_requests":
      return strings.requests.tooManySearches;
    case "not_found":
      return strings.requests.previewNotFound;
    case "bad_gateway":
    case "internal_server_error":
      return strings.requests.providerError;
    default:
      return strings.requests.genericError;
  }
}
