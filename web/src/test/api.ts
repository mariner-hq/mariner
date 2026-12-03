/**
 * Build an openapi-fetch success result for tests: the generated result type includes `response`,
 * so mock `mockResolvedValue(apiOk(data))` instead of hand-writing `{ data, error: undefined }`.
 */
export function apiOk<T>(data: T): { data: T; error: undefined; response: Response } {
  return { data, error: undefined, response: new Response() };
}
