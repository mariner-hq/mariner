import { act, renderHook, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type HlsType from "hls.js";

import { createClientMocksFromRef, createClientMockShape } from "@/test/mocks/client";
import { AUTO_QUALITY_ID } from "@/features/player/hooks/use-player";
import { usePlayerQuality } from "@/features/player/hooks/use-player-quality";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);
const tierPlaylistMock = mocks("streaming.hls.path.get");

function setup() {
  const hlsRef = { current: null as HlsType | null };
  const hlsSessionRef = { current: { sessionId: "sess-1", tiers: ["1080p", "720p"] } };
  const manualLevelRef = { current: null as string | null };
  const videoRef = { current: { currentTime: 0 } as unknown as HTMLVideoElement };
  const setActiveQuality = vi.fn();
  const view = renderHook(() =>
    usePlayerQuality({ hlsRef, hlsSessionRef, manualLevelRef, videoRef, setActiveQuality }),
  );
  hlsRef.current = { nextLevel: null } as unknown as HlsType;
  return { view, hlsRef, manualLevelRef, setActiveQuality };
}

beforeEach(() => {
  tierPlaylistMock.mockReset();
});

describe("usePlayerQuality", () => {
  it("setQuality(auto) goes straight to the auto level without polling", () => {
    const { view, hlsRef, setActiveQuality } = setup();
    act(() => view.result.current.setQuality(AUTO_QUALITY_ID));
    expect(setActiveQuality).toHaveBeenCalledWith(AUTO_QUALITY_ID);
    expect(hlsRef.current?.nextLevel).toBe(-1);
    expect(tierPlaylistMock).not.toHaveBeenCalled();
  });

  it("setQuality switches once the target tier covers the current position", async () => {
    const { view, hlsRef, manualLevelRef, setActiveQuality } = setup();
    // Five 6s segments = a 30s ready window — instantly past the 8s lookahead.
    tierPlaylistMock.mockResolvedValue({
      data: "#EXTM3U\n#EXTINF:6.0,\nseg_0.ts\n#EXTINF:6.0,\nseg_1.ts\n#EXTINF:6.0,\nseg_2.ts\n#EXTINF:6.0,\nseg_3.ts\n#EXTINF:6.0,\nseg_4.ts",
      error: undefined,
    });

    act(() => view.result.current.setQuality("0"));
    await waitFor(() => expect(hlsRef.current?.nextLevel).toBe(0));
    expect(tierPlaylistMock).toHaveBeenCalledWith(
      "sess-1",
      "1080p/playlist.m3u8",
      expect.objectContaining({ parseAs: "text" }),
    );
    expect(manualLevelRef.current).toBe("0");
    expect(setActiveQuality).toHaveBeenCalledWith("0");
  });

  it("is a no-op when no hls instance is attached", () => {
    const { view, hlsRef, setActiveQuality } = setup();
    hlsRef.current = null;
    act(() => view.result.current.setQuality("0"));
    expect(setActiveQuality).toHaveBeenCalledWith("0");
    expect(tierPlaylistMock).not.toHaveBeenCalled();
  });
});
