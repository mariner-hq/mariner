import { describe, expect, it } from "vitest";
import { guestInvalidReason } from "@/features/guest/lib/guest-errors";

describe("guestInvalidReason", () => {
  it("maps the distinct backend codes", () => {
    expect(guestInvalidReason({ code: "share_token_expired", message: "" })).toBe("expired");
    expect(guestInvalidReason({ code: "share_token_revoked", message: "" })).toBe("revoked");
    expect(guestInvalidReason({ code: "share_token_invalid", message: "" })).toBe("notFound");
  });

  it("falls back to notFound for unknown errors", () => {
    expect(guestInvalidReason(new TypeError("network"))).toBe("notFound");
    expect(guestInvalidReason(null)).toBe("notFound");
  });
});
