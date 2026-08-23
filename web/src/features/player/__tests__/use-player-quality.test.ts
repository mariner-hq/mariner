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
  // A realistic hls.js level list: heights match the ladder tiers (hls.js
  // exposes parsed variands in its own order; here it happens to align at
  // [1080p, 720p]).
  hlsRef.current = {
    nextLevel: null,
    levels: [
      { height: 1080, bitrate: 5_000_000, name: "" },
      { height: 720, bitrate: 2_800_000, name: "" },
    ],
  } as unknown as HlsType;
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

  it("resolves the hls.js level by height, not by ladder index, when hls.js reorders levels", async () => {
    const { view, hlsRef, manualLevelRef, setActiveQuality } = setup();
    // hls.js reordered the parsed levels (its ABR heuristic put 480p first),
    // so ladder index 1 ("720p") is hls.js level index 2.
    (hlsRef.current as unknown as { levels: Array<{ height: number; bitrate: number; name: string }> }).levels = [
      { height: 480, bitrate: 1_400_000, name: "" },
      { height: 1080, bitrate: 5_000_000, name: "" },
      { height: 720, bitrate: 2_800_000, name: "" },
    ];
    tierPlaylistMock.mockResolvedValue({
      data: "#EXTM3U\n#EXTINF:6.0,\nseg_0.ts\n#EXTINF:6.0,\nseg_1.ts\n#EXTINF:6.0,\nseg_2.ts\n#EXTINF:6.0,\nseg_3.ts\n#EXTINF:6.0,\nseg_4.ts",
      error: undefined,
    });

    act(() => view.result.current.setQuality("1"));
    // The 720p choice must map to hls.js level 2 (height 720), and the poll
    // still uses the ladder tier URL (active_tiers[1] = "720p").
    await waitFor(() => expect(hlsRef.current?.nextLevel).toBe(2));
    expect(tierPlaylistMock).toHaveBeenCalledWith(
      "sess-1",
      "720p/playlist.m3u8",
      expect.objectContaining({ parseAs: "text" }),
    );
    expect(manualLevelRef.current).toBe("1");
    expect(setActiveQuality).toHaveBeenCalledWith("1");
  });

  it("is a no-op when the parsed levels don't yet cover the choice", () => {
    const { view, hlsRef, setActiveQuality } = setup();
    // No parsed levels yet — can't resolve by height, so don't guess.
    (hlsRef.current as unknown as { levels: unknown[] }).levels = [];
    act(() => view.result.current.setQuality("1"));
    expect(hlsRef.current?.nextLevel).toBeNull();
    expect(tierPlaylistMock).not.toHaveBeenCalled();
    expect(setActiveQuality).toHaveBeenCalledWith("1");
  });
});
