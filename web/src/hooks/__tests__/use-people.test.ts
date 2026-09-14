import { beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import { usePerson } from "@/hooks/use-people";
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

const personGetMock = mocks("people.getById.get");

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
