import { beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { useGenerateTrickplay } from "@/hooks/use-trickplay-generate";
import type { components } from "@/types/api";

type TrickplayGenerateResponse = components["schemas"]["TrickplayGenerateResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const generateMock = mocks("admin.trickplay.generate.post");

const REPORT: TrickplayGenerateResponse = {
  library_id: "lib-1",
  total_pending: 5,
  enqueued: 3,
  dropped: 2,
};

beforeEach(() => {
  generateMock.mockReset();
});

describe("use-trickplay-generate hook", () => {
  it("enqueues the pass scoped to one library and returns the report", async () => {
    generateMock.mockResolvedValue(apiOk(REPORT));

    const { result } = renderHookWithProvider(() => useGenerateTrickplay("lib-1"));
    result.current.mutate(undefined);

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(generateMock).toHaveBeenCalledWith({ library_id: "lib-1" });
    expect(result.current.data).toEqual(REPORT);
  });

  it("runs the pass across every library when no scope is given", async () => {
    generateMock.mockResolvedValue(apiOk({ ...REPORT, library_id: null }));

    const { result } = renderHookWithProvider(() => useGenerateTrickplay());
    result.current.mutate(undefined);

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(generateMock).toHaveBeenCalledWith({ library_id: null });
  });

  it("surfaces a server error (e.g. trickplay not configured)", async () => {
    generateMock.mockRejectedValue({
      code: "service_unavailable",
      message: "trickplay thumbnail generation is not configured on this server",
    });

    const { result } = renderHookWithProvider(() => useGenerateTrickplay("lib-1"));
    result.current.mutate(undefined);

    await vi.waitFor(() => expect(result.current.isError).toBe(true));
    expect(result.current.data).toBeUndefined();
  });
});
