import { beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { useSystemStorage } from "@/hooks/use-system-storage";
import type { components } from "@/types/api";

type StorageResponse = components["schemas"]["StorageResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const storageGetMock = mocks("system.storage.get");

const STORAGE: StorageResponse = {
  total_present_bytes: 2_000_000,
  total_missing_items: 1,
  libraries: [
    { library_id: "lib-1", name: "Movies", present_bytes: 1_500_000, item_count: 10, missing_count: 1, library_type: "movie" },
  ],
  caches: [{ name: "metadata", path: "/var/cache/mariner/metadata", bytes: 128_000 }],
  data_dir: {
    path: "/var/lib/mariner",
    total_bytes: 1_000_000,
    used_bytes: 600_000,
    free_bytes: 400_000,
  },
};

beforeEach(() => {
  storageGetMock.mockReset();
});

describe("use-system-storage hook", () => {
  it("loads the storage footprint from the API", async () => {
    storageGetMock.mockResolvedValue(apiOk(STORAGE));

    const { result } = renderHookWithProvider(() => useSystemStorage());
    expect(result.current.isPending).toBe(true);

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toEqual(STORAGE);
    expect(result.current.data?.total_present_bytes).toBe(2_000_000);
  });

  it("surfaces API errors", async () => {
    storageGetMock.mockRejectedValue(new Error("boom"));

    const { result } = renderHookWithProvider(() => useSystemStorage());
    await vi.waitFor(() => expect(result.current.isError).toBe(true));
  });
});
