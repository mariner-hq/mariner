import { describe, expect, it } from "vitest";
import { payloadValue, valueString } from "@/pages/admin/settings/setting-values";

describe("setting-values", () => {
  it("renders a string list as comma-separated text (WI-6)", () => {
    expect(valueString(["ac3", "eac3"])).toBe("ac3, eac3");
    expect(valueString([])).toBe("");
  });

  it("parses comma-separated text back into a JSON array for stringlist payloads", () => {
    expect(payloadValue("stringlist", "ac3, eac3, dts")).toEqual(["ac3", "eac3", "dts"]);
    expect(payloadValue("stringlist", "ac3")).toEqual(["ac3"]);
    expect(payloadValue("stringlist", " , ")).toEqual([]);
  });

  it("keeps numbers numeric and plain strings as strings", () => {
    expect(payloadValue("u64", "3600")).toBe(3600);
    expect(payloadValue("string", "hello")).toBe("hello");
  });
});
