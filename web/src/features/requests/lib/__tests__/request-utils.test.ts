import { describe, expect, it } from "vitest";
import {
  isProviderUnavailable,
  mediaTypeLabel,
  providerErrorCopy,
  requestStatusLabel,
  requestStatusVariant,
} from "@/features/requests/lib/request-utils";
import { strings } from "@/lib/strings";

describe("request status helpers", () => {
  it("labels and colours every known status", () => {
    expect(requestStatusLabel("pending")).toBe(strings.requests.statusPending);
    expect(requestStatusLabel("added")).toBe(strings.requests.statusAdded);
    expect(requestStatusLabel("declined")).toBe(strings.requests.statusDeclined);
    expect(requestStatusLabel("exists")).toBe(strings.requests.statusExists);

    expect(requestStatusVariant("pending")).toBe("warning");
    expect(requestStatusVariant("added")).toBe("accent");
    expect(requestStatusVariant("exists")).toBe("outline");
    expect(requestStatusVariant("declined")).toBe("destructive");
  });

  it("falls back to the raw token for a future status", () => {
    expect(requestStatusLabel("archived")).toBe("archived");
    expect(requestStatusVariant("archived")).toBe("destructive");
  });

  it("labels movie and TV, and returns null for an absent type", () => {
    expect(mediaTypeLabel("movie")).toBe(strings.requests.mediaTypeLabels.movie);
    expect(mediaTypeLabel("tv")).toBe(strings.requests.mediaTypeLabels.tv);
    expect(mediaTypeLabel(null)).toBeNull();
  });
});

describe("provider error helpers", () => {
  it("treats an outage error as the manual-fallback signal", () => {
    expect(isProviderUnavailable({ code: "service_unavailable", message: "" })).toBe(true);
    expect(isProviderUnavailable({ code: "bad_gateway", message: "" })).toBe(true);
    expect(isProviderUnavailable({ code: "too_many_requests", message: "" })).toBe(true);
    expect(isProviderUnavailable({ code: "internal_server_error", message: "" })).toBe(true);
    expect(isProviderUnavailable({ code: "unprocessable_entity", message: "" })).toBe(false);
    expect(isProviderUnavailable(new Error("network"))).toBe(true);
  });

  it("maps every error code to its copy", () => {
    expect(providerErrorCopy({ code: "service_unavailable", message: "" })).toBe(
      strings.requests.providerNotConfigured,
    );
    expect(providerErrorCopy({ code: "too_many_requests", message: "" })).toBe(
      strings.requests.tooManySearches,
    );
    expect(providerErrorCopy({ code: "not_found", message: "" })).toBe(
      strings.requests.previewNotFound,
    );
    expect(providerErrorCopy({ code: "bad_gateway", message: "" })).toBe(
      strings.requests.providerError,
    );
    expect(providerErrorCopy({ code: "internal_server_error", message: "" })).toBe(
      strings.requests.providerError,
    );
    expect(providerErrorCopy({ code: "conflict", message: "" })).toBe(
      strings.requests.genericError,
    );
    expect(providerErrorCopy(new Error("network"))).toBe(strings.requests.providerError);
  });
});
