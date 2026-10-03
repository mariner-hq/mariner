import { readdirSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { AVATAR_KEYS, avatarUrl, isAvatarKey } from "@/features/profile/lib/avatar-art";

const AVATARS_DIR = resolve(
  dirname(fileURLToPath(import.meta.url)),
  "../../../../public/avatars",
);

describe("avatar manifest", () => {
  it("matches the shipped avatar art", () => {
    const shipped = readdirSync(AVATARS_DIR)
      .filter((file) => file.endsWith(".webp"))
      .map((file) => file.replace(/\.webp$/, ""));
    expect(new Set(shipped)).toEqual(new Set(AVATAR_KEYS));
  });

  it("has unique keys", () => {
    expect(new Set(AVATAR_KEYS).size).toBe(AVATAR_KEYS.length);
  });

  it("builds a route for known keys and rejects unknown ones", () => {
    expect(avatarUrl("12")).toBe("/avatars/12.webp");
    expect(avatarUrl("../etc")).toBeNull();
    expect(avatarUrl(null)).toBeNull();
    expect(isAvatarKey("12-1")).toBe(true);
    expect(isAvatarKey("999")).toBe(false);
  });
});
