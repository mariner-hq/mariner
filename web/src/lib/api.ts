import createClient from "openapi-fetch";
import type { paths } from "@/types/api";

// Typed API client generated from openapi/spec.json (see pnpm run codegen,
// docs/plans/mar-074-web-ui.md). The spec paths are absolute (/api/v1/...) and
// openapi-fetch concatenates baseUrl + path, so baseUrl stays empty. No
// credentials config needed: the httpOnly session cookie from POST /auth/login
// is sent automatically on same-origin requests (MAR-032).
export const api = createClient<paths>({
  baseUrl: "",
});

// Session expiry (MAR-032): a 401 from any non-auth endpoint means the httpOnly
// cookie is gone — send the user back to the login screen. /api/v1/auth/* is
// exempt: /auth/me 401 is the normal logged-out baseline and login 401 is a
// form error, both handled by the pages. Exported so the logic is unit-testable
// without driving openapi-fetch through jsdom's URL parsing.
export const sessionExpiryMiddleware = {
  onResponse({ response }: { response: Response }): void {
    if (response.status === 401 && !response.url.includes("/api/v1/auth/")) {
      window.location.assign("/login");
    }
  },
};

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
  result: { data?: T; error?: ApiErrorBody },
): T {
  if (result.error) throw result.error;
  if (result.data === undefined) throw new ApiError("no_data", "No data in response");
  return result.data;
}
