import createClient from "openapi-fetch";
import type { paths } from "@/types/api";

// Typed API client generated from openapi/spec.json (see pnpm run codegen,
// docs/plans/mar-074-web-ui.md). The spec paths are absolute (/api/v1/...) and
// openapi-fetch concatenates baseUrl + path, so baseUrl stays empty. No
// credentials config needed: the httpOnly session cookie from POST /auth/login
// is sent automatically on same-origin requests.
export const api = createClient<paths>({
  baseUrl: "",
});

// Session expiry: a 401 from any non-auth endpoint means the httpOnly
// cookie is gone — send the user back to the login screen. /api/v1/auth/* is
// exempt: /auth/me 401 is the normal logged-out baseline and login 401 is a
// form error, both handled by the pages. /api/v1/share/* is exempt too: the
// token IS the credential and a 401 there means unknown/expired/revoked, which
// the guest page renders itself — redirecting a guest to /login would break
// that UX. (Note `/api/v1/share-tokens` is admin, not guest: the trailing
// slash keeps it out of this exemption.) Exported so the logic is unit-testable
// without driving openapi-fetch through jsdom's URL parsing.
export const sessionExpiryMiddleware = {
  onResponse({ response }: { response: Response }): void {
    if (
      response.status === 401 &&
      !response.url.includes("/api/v1/auth/") &&
      !response.url.includes("/api/v1/share/")
    ) {
      // Preserve where the user was so login can show the session-expired
      // banner and send them back after signing in (P1.5).
      const current = window.location.pathname + window.location.search;
      window.location.assign(`/login?reason=expired&redirect=${encodeURIComponent(current)}`);
    }
  },
};

/** A same-origin path safe to send window.location to after login. The
 *  redirect param is attacker-controllable from the URL bar, so protocol-
 *  relative ("//host") and absolute URLs are rejected; backslashes are too,
 *  since browsers normalize "\" to "/" in URLs, and C0 control characters
 *  (tab/LF/CR) are stripped by the URL parser before it detects "//" —
 *  "/\n/evil.example" would otherwise normalize to "//evil.example". */
export function isSafeRedirectPath(path: string): boolean {
  if (!path.startsWith("/") || path.startsWith("//") || path.includes("\\")) return false;
  // Reject C0 controls (U+0000–U+001F) and DEL (U+007F) without a regex —
  // eslint's no-control-regex exists because control chars in patterns are
  // usually a mistake; here they are the point.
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

/** Error with a stable machine-readable code and a real stack trace — thrown
 *  where no server error object exists (e.g. empty responses). `isApiError`
 *  accepts it, so every catch stays uniform without losing debuggability. */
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

/**
 * Unwrap an openapi-fetch result, throwing on error and asserting data is
 * present. openapi-fetch returns `{ data?: T; error?: E }` — TypeScript cannot
 * express the mutual-exclusion invariant, so this helper narrows cleanly
 * without a non-null assertion.
 */
export function assertOk<T>(
  result: { data?: T; error?: ApiErrorBody; response?: Response },
): T {
  if (result.error) throw result.error;
  if (result.data === undefined) {
    // 204 is success with intentionally no body (every DELETE in the API).
    // Do not turn a completed delete into a client-side error.
    if (result.response?.status === 204) return undefined as T;
    throw new ApiError("no_data", "No data in response");
  }
  return result.data;
}
