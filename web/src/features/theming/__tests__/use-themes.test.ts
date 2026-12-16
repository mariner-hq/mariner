import { afterAll, beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { useDeleteTheme, useThemes } from "@/features/theming/hooks/use-themes";
import { arStrings } from "@/lib/i18n/ar";

vi.hoisted(() => {
  vi.stubGlobal("__MARINER_LOCALE__", { profileLanguage: "ar" });
});
afterAll(() => vi.unstubAllGlobals());

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const listGet = mocks("theme.themes.get");
const deleteTheme = mocks("theme.admin.themes.deleteById.delete");

const THEME = {
  id: "mariner-light",
  name: "Mariner Light",
  description: null,
  source: "builtin" as const,
  active: true,
};

beforeEach(() => {
  listGet.mockReset();
  deleteTheme.mockReset();
});

describe("use-themes", () => {
  it("localizes built-ins and preserves unknown packages from newer servers", async () => {
    const unknown = { ...THEME, id: "future", name: "Future", active: false };
    listGet.mockResolvedValue(apiOk([THEME, unknown]));
    const { result } = renderHookWithProvider(() => useThemes());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toEqual([
      { ...THEME, ...arStrings.builtinThemes["mariner-light"] },
      unknown,
    ]);
  });

  it("deletes an uploaded package by id", async () => {
    deleteTheme.mockResolvedValue({
      data: undefined,
      error: undefined,
      response: new Response(null, { status: 204 }),
    });
    const { result } = renderHookWithProvider(() => useDeleteTheme());
    result.current.mutate("custom");
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(deleteTheme).toHaveBeenCalledWith("custom");
  });
});
