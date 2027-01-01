import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api, isApiError, assertOk, assertSuccess, isSafeRedirectPath, sessionExpiryMiddleware } from "@/lib/api";

describe("api client", () => {
  it("checks status independently of an empty or malformed error body", () => {
    const response = new Response(null, { status: 500 });
    for (const error of [undefined, "", null, "gateway error"]) {
      expect(() => assertSuccess({ response, error })).toThrow();
    }
    expect(() => assertOk({ data: "untrusted", response })).toThrow();
    expect(() => assertSuccess({ response: new Response(null, { status: 204 }) })).not.toThrow();
  });

  it("provides a typed openapi-fetch client", () => {
    expect(api).toBeDefined();
    expect(typeof api.GET).toBe("function");
    expect(typeof api.POST).toBe("function");
  });

  it("isApiError recognizes the backend ErrorBody shape", () => {
    expect(isApiError({ code: "not_found", message: "nope" })).toBe(true);
    expect(isApiError({ code: 404 })).toBe(false);
    expect(isApiError(new TypeError("network down"))).toBe(false);
    expect(isApiError(null)).toBe(false);
  });

  it("assertOk rejects a plain-text HLS query error without exposing server text", () => {
    const read = () => assertOk({ error: "duplicate field audio_index", response: new Response(null, { status: 400 }) });
    expect(read).toThrow();
    expect(read).not.toThrow("duplicate field audio_index");
  });

  it("assertOk returns data when present and no error", () => {
    expect(assertOk({ data: "hello", error: undefined })).toBe("hello");
  });

  it("assertOk throws the error object when error is present", () => {
    const err = { code: "test", message: "fail" };
    expect(() => assertOk({ data: undefined, error: err })).toThrow();
  });

  it("assertOk treats a 204 as success (deletes have no body)", () => {
    expect(
      assertOk({
        data: undefined,
        error: undefined,
        response: new Response(null, { status: 204 }),
      }),
    ).toBeUndefined();
  });

  it("assertOk still rejects an empty 200", () => {
    expect(() =>
      assertOk({
        data: undefined,
        error: undefined,
        response: new Response(null, { status: 200 }),
      }),
    ).toThrow();
  });
});

describe("session-expiry middleware", () => {
  const assignMock = vi.fn();
  const originalLocation = window.location;

  beforeEach(() => {
    assignMock.mockClear();
    // jsdom's Location.assign is non-redefinable — swap the whole object.
    Object.defineProperty(window, "location", {
      configurable: true,
      value: { assign: assignMock, pathname: "/library", search: "?q=film" },
    });
  });

  afterEach(() => {
    Object.defineProperty(window, "location", { configurable: true, value: originalLocation });
  });

  it("redirects to /login with the reason and original target on a non-auth 401", () => {
    const response = new Response("{}", { status: 401 }); // url is "" — no auth path
    sessionExpiryMiddleware.onResponse({ response });
    expect(assignMock).toHaveBeenCalledWith("/login?reason=expired&redirect=%2Flibrary%3Fq%3Dfilm");
  });

  it("skips auth-endpoint 401s (the logged-out baseline)", () => {
    const response = new Response("{}", { status: 401 });
    Object.defineProperty(response, "url", { value: "http://localhost/api/v1/auth/me" });
    sessionExpiryMiddleware.onResponse({ response });
    expect(assignMock).not.toHaveBeenCalled();
  });

  it("skips guest share 401s (the token is the credential)", () => {
    const response = new Response("{}", { status: 401 });
    Object.defineProperty(response, "url", { value: "http://localhost/api/v1/share/abc" });
    sessionExpiryMiddleware.onResponse({ response });
    expect(assignMock).not.toHaveBeenCalled();
  });

  it("still redirects admin share-token 401s", () => {
    const response = new Response("{}", { status: 401 });
    Object.defineProperty(response, "url", { value: "http://localhost/api/v1/share-tokens" });
    sessionExpiryMiddleware.onResponse({ response });
    expect(assignMock).toHaveBeenCalledWith("/login?reason=expired&redirect=%2Flibrary%3Fq%3Dfilm");
  });

  it("skips non-401 responses", () => {
    const response = new Response("{}", { status: 200 });
    sessionExpiryMiddleware.onResponse({ response });
    expect(assignMock).not.toHaveBeenCalled();
  });
});

describe("isSafeRedirectPath", () => {
  it("accepts same-origin paths", () => {
    expect(isSafeRedirectPath("/library?q=film")).toBe(true);
    expect(isSafeRedirectPath("/player/abc")).toBe(true);
    expect(isSafeRedirectPath("/")).toBe(true);
  });

  it("rejects protocol-relative and absolute URLs", () => {
    expect(isSafeRedirectPath("//evil.example")).toBe(false);
    expect(isSafeRedirectPath("https://evil.example")).toBe(false);
    expect(isSafeRedirectPath("")).toBe(false);
  });

  it("rejects backslash tricks (browsers normalize \\ to / in URLs)", () => {
    expect(isSafeRedirectPath("/\\evil.example")).toBe(false);
  });

  it("rejects C0 control characters (browsers strip them before URL parsing)", () => {
    // "/\n/evil.example" would otherwise normalize to "//evil.example".
    expect(isSafeRedirectPath("/\n/evil.example")).toBe(false);
    expect(isSafeRedirectPath("/\t/evil.example")).toBe(false);
    expect(isSafeRedirectPath("/\r/evil.example")).toBe(false);
  });
});
