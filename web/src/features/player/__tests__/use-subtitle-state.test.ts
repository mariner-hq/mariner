import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { useSubtitleState } from "@/features/player/hooks/use-subtitle-state";
import { SUBTITLE_STYLE_KEY } from "@/features/player/lib/player-constants";
import { FakeLocalStorage } from "@/test/mocks";
import type { components } from "@/types/api";

type SubtitleResponse = components["schemas"]["SubtitleResponse"];

function track(overrides: Partial<SubtitleResponse> = {}): SubtitleResponse {
  return {
    id: "sub-1",
    media_item_id: "item-1",
    language: "en",
    format: "vtt",
    source: "embedded",
    forced: false,
    is_default: true,
    servable: true,
    burnable: false,
    hearing_impaired: false,
    created_at: 1_700_000_000,
    updated_at: 1_700_000_000,
    ...overrides,
  };
}

beforeEach(() => {
  FakeLocalStorage.reset();
  vi.stubGlobal("localStorage", FakeLocalStorage);
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("useSubtitleState", () => {
  it("auto-selects the default track once tracks arrive", () => {
    const { result } = renderHook(() => useSubtitleState("item-1", [track()]));
    expect(result.current.subtitle).toBe("sub-1");
  });

  it("does not auto-select when no track is marked default", () => {
    const { result } = renderHook(() => useSubtitleState("item-1", [track({ is_default: false })]));
    expect(result.current.subtitle).toBeNull();
  });

  it("a manual Off choice suppresses the default-track auto-select", () => {
    const { result, rerender } = renderHook(() => useSubtitleState("item-1", [track()]));
    expect(result.current.subtitle).toBe("sub-1"); // auto-selected

    act(() => result.current.setSubtitle(null)); // user turns subtitles off
    rerender(); // effect re-runs with subtitle === null — must not re-select
    expect(result.current.subtitle).toBeNull();
  });

  it("a manual choice wins when tracks arrive later", () => {
    const { result, rerender } = renderHook(
      ({ tracks }: { tracks: SubtitleResponse[] | undefined }) => useSubtitleState("item-1", tracks),
      { initialProps: { tracks: undefined as SubtitleResponse[] | undefined } },
    );
    act(() => result.current.setSubtitle("sub-1"));

    rerender({ tracks: [track({ id: "sub-2" })] }); // a different default arrives
    expect(result.current.subtitle).toBe("sub-1"); // user's choice kept
  });

  it("resets the selection and offset when the item changes", () => {
    const { result, rerender } = renderHook(
      ({ itemId, tracks }: { itemId: string; tracks: SubtitleResponse[] }) => useSubtitleState(itemId, tracks),
      { initialProps: { itemId: "item-1", tracks: [track()] } },
    );
    expect(result.current.subtitle).toBe("sub-1");
    act(() => result.current.setSubtitleOffset(12));

    rerender({ itemId: "item-2", tracks: [] });
    expect(result.current.subtitle).toBeNull();
    expect(result.current.subtitleOffset).toBe(0);
  });

  it("clamps the sync offset to ±30s", () => {
    const { result } = renderHook(() => useSubtitleState("item-1", []));
    act(() => result.current.setSubtitleOffset(999));
    expect(result.current.subtitleOffset).toBe(30);
    act(() => result.current.setSubtitleOffset(-999));
    expect(result.current.subtitleOffset).toBe(-30);
  });

  it("persists the appearance preference per browser and loads it back", () => {
    const { result } = renderHook(() => useSubtitleState("item-1", []));
    act(() =>
      result.current.setSubtitleStyle({ size: "lg", color: "yellow", background: "none", position: "high" }),
    );
    expect(JSON.parse(window.localStorage.getItem(SUBTITLE_STYLE_KEY)!)).toEqual({
      size: "lg",
      color: "yellow",
      background: "none",
      position: "high",
    });

    const { result: reloaded } = renderHook(() => useSubtitleState("item-1", []));
    expect(reloaded.current.subtitleStyle).toEqual({
      size: "lg",
      color: "yellow",
      background: "none",
      position: "high",
    });
  });
});
