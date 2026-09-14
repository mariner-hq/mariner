import { beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import { useGenre } from "@/hooks/use-genres";
import { apiOk } from "@/test/api";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);

const genreGetMock = mocks("genres.getById.get");

const GENRE = { id: "g-1", name: "action", item_count: 2, created_at: 1, updated_at: 1 };

beforeEach(() => {
  genreGetMock.mockReset();
});

describe("useGenre", () => {
  it("fetches a genre by id", async () => {
    genreGetMock.mockResolvedValue(apiOk(GENRE));

    const { result } = renderHookWithProvider(() => useGenre("g-1"));

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toEqual(GENRE);
    expect(genreGetMock).toHaveBeenCalledWith("g-1");
  });
});
