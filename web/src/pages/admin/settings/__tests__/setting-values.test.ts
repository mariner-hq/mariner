import { describe, expect, it } from "vitest";
import {
  bytesToGib,
  gibToBytes,
  payloadValue,
  valueString,
} from "@/pages/admin/settings/setting-values";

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

  it("edits byte caps in GiB while storing bytes", () => {
    expect(bytesToGib("53687091200")).toBe("50");
    expect(bytesToGib("0")).toBe("0");
    expect(gibToBytes("50")).toBe("53687091200");
    expect(gibToBytes("0.5")).toBe("536870912");
    expect(gibToBytes("nope")).toBe("0");
    expect(payloadValue("bytes", gibToBytes("2"))).toBe(2147483648);
  });
});
