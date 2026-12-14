import { describe, expect, it } from "vitest";
import {
  keyedProviderForSettingKey,
  validationStateFromError,
  validationStateFromResult,
} from "../provider-validation";
import { strings } from "@/lib/strings";

describe("provider-validation", () => {
  it("maps valid and unverified responses and treats unknown statuses as errors", () => {
    expect(validationStateFromResult("valid")).toEqual({ status: "valid" });
    expect(validationStateFromResult("unverified")).toEqual({ status: "unverified" });
    expect(validationStateFromResult("ok")).toEqual({
      status: "error",
      message: strings.providers.unexpectedResponse,
    });
    expect(validationStateFromResult("")).toEqual({
      status: "error",
      message: strings.providers.unexpectedResponse,
    });
  });

  it("maps invalid_credentials errors separately from other failures", () => {
    expect(
      validationStateFromError({ code: "invalid_credentials", message: "TMDb authentication failed" }),
    ).toEqual({ status: "invalid", message: "TMDb authentication failed" });
    expect(validationStateFromError({ code: "internal", message: "boom" })).toEqual({
      status: "error",
      message: "boom",
    });
    expect(validationStateFromError(new Error("network"))).toEqual({
      status: "error",
      message: strings.common.unknownError,
    });
  });

  it("maps only the two provider key settings", () => {
    expect(keyedProviderForSettingKey("providers.tmdb.key")).toBe("tmdb");
    expect(keyedProviderForSettingKey("providers.tvdb.key")).toBe("tvdb");
    expect(keyedProviderForSettingKey("providers.tvmaze.enabled")).toBeNull();
  });
});
