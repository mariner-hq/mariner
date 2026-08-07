import { describe, expect, it } from "vitest";
import { renderHookWithProvider } from "@/test/render-page";
import { useAdminUser, useAdminUsers, useUserSettings } from "@/hooks/use-admin-users";

describe("use-admin-user hooks", () => {
  it("useAdminUsers returns the fixture users", () => {
    const { result } = renderHookWithProvider(() => useAdminUsers());
    const users = result.current.data ?? [];
    expect(users.length).toBeGreaterThan(0);
    expect(users.some((user) => user.is_admin)).toBe(true);
  });

  it("useAdminUser resolves one user by id", () => {
    const { result } = renderHookWithProvider(() => useAdminUser("u-admin"));
    expect(result.current.data?.id).toBe("u-admin");
  });

  it("useUserSettings returns the per-user settings", () => {
    const { result } = renderHookWithProvider(() => useUserSettings("u-user"));
    expect(result.current.data?.screenTimeEnabled).toBe(true);
    expect(result.current.data?.dailyLimitMinutes).toBeGreaterThan(0);
    expect(result.current.data?.libraryIds.length).toBeGreaterThan(0);
  });
});
