import { afterEach, describe, expect, it, vi } from "vitest";
// Imported BEFORE the component-under-test (which pulls in the mocked
// client) — vitest hoists vi.mock above imports, so the factory needs this
// binding initialized before the mock is first requested.
import { createClientMockShape } from "@/test/mocks/client";
import { render, screen, waitFor } from "@testing-library/react";
import {
  DEFAULT_SUBTITLE_STYLE,
  PlayerContext,
  PlayerPositionContext,
  type PlayerContextValue,
  type SubtitleStyle,
} from "@/features/player/hooks/use-player";
import { SubtitleLayer } from "@/features/player/components/SubtitleLayer";
import { parseWebVtt } from "@/features/player/lib/webvtt";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

const VTT = "WEBVTT\n\n00:00:01.000 --> 00:00:04.000\nHello there\n";

function subtitleMock() {
  const shape = clientRef.current;
  if (!shape) throw new Error("client mock not initialized");
  return vi.mocked(shape.subtitles.items.subtitles.getById.get);
}

/** Minimal contexts: the layer reads `state.subtitleStyle` from the player
 *  context and `position` from the high-frequency telemetry context. */
function renderLayer(position: number, subtitleStyle: SubtitleStyle = DEFAULT_SUBTITLE_STYLE) {
  const value = { state: { subtitleStyle } } as unknown as PlayerContextValue;
  const positionValue = { position, buffered: 0, duration: 0, sessionStart: 0, seekingDisabled: false };
  return render(
    <PlayerPositionContext.Provider value={positionValue}>
      <PlayerContext.Provider value={value}>
        <SubtitleLayer itemId="item-1" trackId="sub-1" offset={0} />
      </PlayerContext.Provider>
    </PlayerPositionContext.Provider>,
  );
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.clearAllMocks();
});

describe("parseWebVtt", () => {
  it("parses cue timings and multi-line payloads", () => {
    const cues = parseWebVtt(`WEBVTT

1
00:00:01.000 --> 00:00:04.000 align:start
Hello there
world

00:01:30.500 --> 00:01:35.250
Second cue
`);

    expect(cues).toEqual([
      { start: 1, end: 4, text: "Hello there\nworld" },
      { start: 90.5, end: 95.25, text: "Second cue" },
    ]);
  });

  it("handles minutes-only timestamps and strips inline tags", () => {
    const cues = parseWebVtt(`WEBVTT

00:12.000 --> 00:15.000
<c.red>Colored</c> &amp; <b>bold</b>

00:20.000 --> 00:21.000
<v Narrator>Voice line
`);

    expect(cues).toHaveLength(2);
    expect(cues[0].start).toBe(12);
    expect(cues[0].text).toBe("Colored & bold");
    expect(cues[1].text).toBe("Voice line");
  });

  it("skips STYLE/NOTE blocks and returns nothing for junk", () => {
    const cues = parseWebVtt(`WEBVTT

STYLE
::cue { color: red }

NOTE this is a comment

00:00:02.000 --> 00:00:03.000
Hi
`);
    expect(cues).toEqual([{ start: 2, end: 3, text: "Hi" }]);
    expect(parseWebVtt("not a vtt at all")).toEqual([]);
  });
});

describe("SubtitleLayer", () => {
  it("renders the active cue with the chosen appearance", async () => {
    subtitleMock().mockResolvedValue({ data: VTT, error: undefined });
    renderLayer(2, { size: "lg", color: "yellow", background: "solid", position: "high" });

    const cue = await screen.findByText("Hello there");
    // The line text lives in a span — the appearance classes sit on the box.
    const box = cue.parentElement;
    expect(box?.className).toContain("text-8xl");
    expect(box?.className).toContain("text-yellow-300");
    expect(box?.className).toContain("bg-black");

    // High position lifts the overlay off the bottom edge (no crop, no black
    // bar — the cue box floats over the video).
    await waitFor(() => expect(box?.parentElement?.className).toContain("subtitle-anchor-high"));
  });

  it("defaults to normal white-on-translucent at the low position", async () => {
    subtitleMock().mockResolvedValue({ data: VTT, error: undefined });
    renderLayer(2);

    const cue = await screen.findByText("Hello there");
    const box = cue.parentElement;
    expect(box?.className).toContain("text-5xl");
    expect(box?.className).toContain("text-white");
    expect(box?.className).toContain("bg-black/60");
    expect(box?.parentElement?.className).toContain("subtitle-anchor-low");
  });

  it("shows nothing outside the cue window or with no track", async () => {
    subtitleMock().mockResolvedValue({ data: VTT, error: undefined });
    const { rerender } = renderLayer(10);
    expect(screen.queryByText("Hello there")).toBeNull();

    rerender(
      <PlayerPositionContext.Provider
        value={{ position: 2, buffered: 0, duration: 0, sessionStart: 0, seekingDisabled: false }}
      >
        <PlayerContext.Provider value={{ state: { subtitleStyle: DEFAULT_SUBTITLE_STYLE } } as unknown as PlayerContextValue}>
          <SubtitleLayer itemId="item-1" trackId={null} offset={0} />
        </PlayerContext.Provider>
      </PlayerPositionContext.Provider>,
    );
    expect(screen.queryByText("Hello there")).toBeNull();
  });
});
