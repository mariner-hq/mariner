import { strings } from "@/lib/strings";
import type { components } from "@/types/api";

export type ShareTokenResponse = components["schemas"]["ShareTokenResponse"];
export type LibraryResponse = components["schemas"]["LibraryResponse"];

export type TokenStatus = "active" | "expired" | "revoked";

export const STATUS_VARIANT = {
  active: "accent",
  expired: "muted",
  revoked: "destructive",
} as const satisfies Record<TokenStatus, "accent" | "muted" | "destructive">;

/** Derive a token's status from its rows: revocation wins over expiry; an
 *  unrevoked token with a past `expires_at` is expired. */
export function tokenStatus(token: ShareTokenResponse, now = Date.now()): TokenStatus {
  if (token.revoked_at != null) return "revoked";
  if (token.expires_at != null && token.expires_at * 1000 <= now) return "expired";
  return "active";
}

export function statusLabel(status: TokenStatus): string {
  if (status === "active") return strings.admin.shares.active;
  if (status === "expired") return strings.admin.shares.expired;
  return strings.admin.shares.revoked;
}

/** Human label for a token's scope kind. */
export function scopeLabel(scopeType: string): string {
  if (scopeType === "server") return strings.admin.shares.serverScope;
  if (scopeType === "item") return strings.admin.shares.itemScope;
  return strings.admin.shares.libraryScope;
}

/** What the token points at: the library name when it resolves against the
 *  library list, the whole server for a server token, otherwise the raw id —
 *  never fabricated copy. */
export function targetLabel(token: ShareTokenResponse, libraries: LibraryResponse[]): string {
  if (token.scope_type === "server") return strings.admin.shares.serverScope;
  if (token.scope_type === "library") {
    return libraries.find((library) => library.id === token.library_id)?.name ?? token.library_id ?? token.token;
  }
  return token.item_id ?? token.token;
}

export const SCOPE_OPTIONS = [
  { value: "library", label: strings.admin.shares.libraryScope },
  { value: "item", label: strings.admin.shares.itemScope },
  { value: "server", label: strings.admin.shares.serverScope },
] as const;
export type ScopeType = (typeof SCOPE_OPTIONS)[number]["value"];

/** Narrow a raw select value to the scope union. */
export function isScope(value: string): value is ScopeType {
  return SCOPE_OPTIONS.some((option) => option.value === value);
}

export const EXPIRY_OPTIONS = [
  { value: "24h", label: strings.admin.shares.hours24, seconds: 24 * 3600 },
  { value: "7d", label: strings.admin.shares.days7, seconds: 7 * 24 * 3600 },
  { value: "30d", label: strings.admin.shares.days30, seconds: 30 * 24 * 3600 },
  { value: "never", label: strings.admin.shares.never, seconds: null },
] as const;
export type ExpiryValue = (typeof EXPIRY_OPTIONS)[number]["value"];

/** The share link sent to a guest — the guest UI page (token-scoped browse
 *  and stream), not the raw API endpoint. */
export function shareLink(token: string): string {
  return `${window.location.origin}/share/${token}`;
}
