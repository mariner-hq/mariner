import { describe, expect, it, vi } from "vitest";
import { renderHook } from "@testing-library/react";
import { useCurrentUser } from "@/hooks/use-auth";
import { useTheme } from "@/features/theming/hooks/use-theme";
import { useShowRating } from "@/features/profile/hooks/use-show-rating";
import { authSession } from "@/test/mocks/auth";

vi.mock("@/hooks/use-auth", () => ({ useCurrentUser: vi.fn() }));
vi.mock("@/features/theming/hooks/use-theme", () => ({ useTheme: vi.fn() }));

const userMock = vi.mocked(useCurrentUser);
const themeMock = vi.mocked(useTheme);

function themeWith(showRatingText: boolean) {
  return { capabilities: { showRatingText } } as never;
}

describe("useShowRating", () => {
  it("fails closed until the profile is known", () => {
    userMock.mockReturnValue({ data: undefined, error: undefined, isLoading: true } as never);
    themeMock.mockReturnValue(themeWith(true));
    expect(renderHook(() => useShowRating()).result.current).toBe(false);
  });

  it("hides rating text for a kid even when the theme allows it", () => {
    userMock.mockReturnValue(authSession({ kind: "kid" }) as never);
    themeMock.mockReturnValue(themeWith(true));
    expect(renderHook(() => useShowRating()).result.current).toBe(false);
  });

  it("follows the theme capability for other personas", () => {
    userMock.mockReturnValue(authSession({ kind: "standard" }) as never);
    themeMock.mockReturnValue(themeWith(false));
    expect(renderHook(() => useShowRating()).result.current).toBe(false);

    themeMock.mockReturnValue(themeWith(true));
    expect(renderHook(() => useShowRating()).result.current).toBe(true);

    themeMock.mockReturnValue(null);
    expect(renderHook(() => useShowRating()).result.current).toBe(true);
  });
});
