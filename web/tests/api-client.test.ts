import { describe, expect, it } from "vitest";
import { api, isApiError } from "../src/lib/api";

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
});
