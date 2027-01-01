import createClient from "openapi-fetch";
import { activeLocale, localizedLabel, strings } from "@/lib/strings";
import type { paths } from "@/types/api";

// Typed client generated from openapi/spec.json. Spec paths are absolute (/api/v1/...), so baseUrl
// stays empty; the httpOnly session cookie rides along on same-origin requests.
export const api = createClient<paths>({
  baseUrl: "",
});

// Session expiry: a 401 from any other endpoint means the httpOnly cookie is gone, so send the user
// to login. /auth/* is exempt (a 401 there is the logged-out baseline or a form error) and so is
// /share/* (the token is the credential; the guest page renders the 401 itself). The trailing slash
// keeps admin `/api/v1/share-tokens` out of the exemption. Exported for unit tests.
export const sessionExpiryMiddleware = {
  onResponse({ response }: { response: Response }): void {
    if (
      response.status === 401 &&
      !response.url.includes("/api/v1/auth/") &&
      !response.url.includes("/api/v1/share/")
    ) {
      // Preserve where the user was so login can offer a return after signing in.
      const current = window.location.pathname + window.location.search;
      window.location.assign(`/login?reason=expired&redirect=${encodeURIComponent(current)}`);
    }
  },
};

/** A same-origin path safe to redirect to after login. The param is attacker-controllable: reject
 *  protocol-relative ("//host") and absolute URLs, backslashes (browsers normalize "\" to "/"), and
 *  C0 controls (the URL parser strips tab/LF/CR before detecting "//"). */
export function isSafeRedirectPath(path: string): boolean {
  if (!path.startsWith("/") || path.startsWith("//") || path.includes("\\")) return false;
  // Reject C0 controls and DEL without a regex: control chars in patterns are usually a mistake
  // (no-control-regex), but here they are the point.
  for (let i = 0; i < path.length; i++) {
    const code = path.charCodeAt(i);
    if (code <= 0x1f || code === 0x7f) return false;
  }
  return true;
}

// Middleware attaches to the client instance (openapi-fetch `use()`), not the
// client options.
api.use(sessionExpiryMiddleware);

/** The standard API error body (mirrors ErrorBody in crates/api/src/error.rs). */
export interface ApiErrorBody {
  code: string;
  message: string;
}

/** Present stable error codes in the UI language. Keep the server's diagnostic
 * intact on the error object for callers that inspect it. */
export function apiErrorMessage(error: ApiErrorBody): string {
  if (activeLocale === "en" && error.message) return error.message;
  switch (error.code) {
    case "share_token_invalid": return strings.guest.invalidLink;
    case "share_token_expired": return strings.guest.expired;
    case "share_token_revoked": return strings.guest.revoked;
    default: return localizedLabel(strings.apiErrors, error.code, strings.common.unknownError);
  }
}

/** Error with a stable machine-readable code and a real stack trace, thrown where no server error
 *  object exists; `isApiError` accepts it so every catch stays uniform. */
export class ApiError extends Error {
  readonly code: string;

  constructor(code: string, message: string) {
    super(message);
    this.name = "ApiError";
    this.code = code;
  }
}

export function isApiError(error: unknown): error is ApiErrorBody {
  return (
    typeof error === "object" &&
    error !== null &&
    "code" in error &&
    typeof error.code === "string" &&
    "message" in error &&
    typeof error.message === "string"
  );
}

/** Empty bodies can leave both data and error undefined, even on failure. */
export function assertSuccess(result: { error?: unknown; response?: Response }): void {
  if (isApiError(result.error)) throw result.error;
  if (result.error != null || result.response?.ok === false) {
    throw new ApiError("request_failed", strings.error.generic);
  }
}

/**
 * Unwrap an openapi-fetch result. `{ data?: T; error?: E }` is mutual-exclusion at runtime but not in
 * the type system, so this narrows without a non-null assertion.
 */
export function assertOk<T>(
  result: { data?: T; error?: ApiErrorBody | string; response?: Response },
): T {
  assertSuccess(result);
  if (result.data === undefined) {
    // 204 is success with intentionally no body (every DELETE) — not a client-side error.
    if (result.response?.status === 204) return undefined as T;
    throw new ApiError("no_data", strings.apiErrors.no_data);
  }
  return result.data;
}
