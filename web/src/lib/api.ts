import createClient from "openapi-fetch";
import type { paths } from "../types/api";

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
    typeof (error as ApiErrorBody).code === "string" &&
    typeof (error as ApiErrorBody).message === "string"
  );
}
