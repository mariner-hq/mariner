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

/** The standard API error body (mirrors ErrorBody in crates/api/src/error.rs). */
export interface ApiErrorBody {
  code: string;
  message: string;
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
  if (result.data === undefined) throw new Error("no data in response");
  return result.data;
}
