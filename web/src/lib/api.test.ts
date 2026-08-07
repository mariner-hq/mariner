import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api, isApiError, assertOk, sessionExpiryMiddleware } from "@/lib/api";

describe("api client", () => {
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

  it("assertOk returns data when present and no error", () => {
    expect(assertOk({ data: "hello", error: undefined })).toBe("hello");
  });

  it("assertOk throws the error object when error is present", () => {
    const err = { code: "test", message: "fail" };
    expect(() => assertOk({ data: undefined, error: err })).toThrow();
  });
});

describe("session-expiry middleware (MAR-032)", () => {
  const assignMock = vi.fn();
  const originalLocation = window.location;

  beforeEach(() => {
    assignMock.mockClear();
    // jsdom's Location.assign is non-redefinable — swap the whole object.
    Object.defineProperty(window, "location", { configurable: true, value: { assign: assignMock } });
  });

  afterEach(() => {
    Object.defineProperty(window, "location", { configurable: true, value: originalLocation });
  });

  it("redirects to /login on a non-auth 401", () => {
    const response = new Response("{}", { status: 401 }); // url is "" — no auth path
    sessionExpiryMiddleware.onResponse({ response });
    expect(assignMock).toHaveBeenCalledWith("/login");
  });

  it("skips auth-endpoint 401s (the logged-out baseline)", () => {
    const response = new Response("{}", { status: 401 });
    Object.defineProperty(response, "url", { value: "http://localhost/api/v1/auth/me" });
    sessionExpiryMiddleware.onResponse({ response });
    expect(assignMock).not.toHaveBeenCalled();
  });

  it("skips non-401 responses", () => {
    const response = new Response("{}", { status: 200 });
    sessionExpiryMiddleware.onResponse({ response });
    expect(assignMock).not.toHaveBeenCalled();
  });
});
