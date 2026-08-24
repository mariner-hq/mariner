import { beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { makeMovieEntry } from "@/test/factories";
import { renderHookWithProvider } from "@/test/render-page";
import { usePerson, usePersonCredits } from "@/hooks/use-people";
import { apiOk } from "@/test/api";
import { entryTitle } from "@/lib/library-item";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);

const personGetMock = mocks("people.getById.get");
const creditsGetMock = mocks("people.credits.get");

const PERSON = {
  id: "person-1",
  name: "Actor One",
  credit_count: 2,
  headshot_url: null,
  created_at: 1,
  updated_at: 1,
};

beforeEach(() => {
  personGetMock.mockReset();
  creditsGetMock.mockReset();
});

describe("usePerson", () => {
  it("fetches a person by id", async () => {
    personGetMock.mockResolvedValue(apiOk(PERSON));

    const { result } = renderHookWithProvider(() => usePerson("person-1"));

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toEqual(PERSON);
    expect(personGetMock).toHaveBeenCalledWith("person-1");
  });

  it("is disabled when id is empty string", () => {
    const { result } = renderHookWithProvider(() => usePerson(""));

    expect(result.current.fetchStatus).toBe("idle");
    expect(personGetMock).not.toHaveBeenCalled();
  });
});

describe("usePersonCredits", () => {
  it("fetches the person's credits", async () => {
    const credits = [makeMovieEntry({ id: "item-1", title: "Credited" })];
    creditsGetMock.mockResolvedValue(apiOk({ items: credits, total: 1, offset: 0, limit: 24 }));

    const { result } = renderHookWithProvider(() => usePersonCredits("person-1"));

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    const first = result.current.data?.items[0];
    expect(first ? entryTitle(first) : null).toBe("Credited");
    expect(creditsGetMock).toHaveBeenCalledWith("person-1", { limit: 24 });
  });
});
