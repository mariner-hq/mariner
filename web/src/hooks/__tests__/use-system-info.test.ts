import { beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { useSystemInfo } from "@/hooks/use-system-info";
import type { components } from "@/types/api";

type SystemInfoResponse = components["schemas"]["SystemInfoResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const infoGetMock = mocks("system.info.get");

const SYSTEM_INFO: SystemInfoResponse = {
  server_name: "Mariner",
  version: "0.1.0",
  uptime_seconds: 3_600,
  hostname: "media-box",
  os: "Linux",
  arch: "x86_64",
  counts: {
    libraries: 2,
    items: 100,
    shows: 12,
    movies: 80,
    users: 3,
    active_sessions: 1,
    active_downloads: 0,
    missing_items: 1,
    missing_metadata: 4,
    needs_review: 2,
    fallback_items: 0,
    total_media_bytes: 1_024,
  },
};

beforeEach(() => {
  infoGetMock.mockReset();
});

describe("use-system-info hook", () => {
  it("loads server identity and counters from the API", async () => {
    infoGetMock.mockResolvedValue(apiOk(SYSTEM_INFO));

    const { result } = renderHookWithProvider(() => useSystemInfo());
    expect(result.current.isPending).toBe(true);

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toEqual(SYSTEM_INFO);
    expect(result.current.data?.counts.items).toBe(100);
  });

  it("surfaces API errors", async () => {
    infoGetMock.mockRejectedValue(new Error("boom"));

    const { result } = renderHookWithProvider(() => useSystemInfo());
    await vi.waitFor(() => expect(result.current.isError).toBe(true));
  });
});
