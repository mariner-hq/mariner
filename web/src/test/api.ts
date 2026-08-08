/**
 * Build an openapi-fetch success result for tests. The generated client's
 * result type includes `response: Response` (which the mocks never inspect),
 * so mock `mockResolvedValue(apiOk(data))` instead of hand-writing
 * `{ data, error: undefined }` at every call site.
 */
export function apiOk<T>(data: T): { data: T; error: undefined; response: Response } {
  return { data, error: undefined, response: new Response() };
}
