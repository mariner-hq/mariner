import { describe, expect, it, vi } from "vitest";
import { renderHook } from "@testing-library/react";
import { usePlayerShortcuts, type PlayerShortcutHandlers } from "@/features/player/hooks/use-player-shortcuts";

function makeHandlers(): PlayerShortcutHandlers & Record<string, ReturnType<typeof vi.fn>> {
  return {
    togglePlay: vi.fn(),
    seekBy: vi.fn(),
    changeVolume: vi.fn(),
    toggleMute: vi.fn(),
    toggleFullscreen: vi.fn(),
    togglePip: vi.fn(),
    closeOverlays: vi.fn(),
    skip: vi.fn(),
  };
}

/** Dispatch a keydown on the window and return the event so the test can
 *  assert on `defaultPrevented`. */
function press(key: string): KeyboardEvent {
  const event = new KeyboardEvent("keydown", { key, cancelable: true, bubbles: true });
  window.dispatchEvent(event);
  return event;
}

describe("usePlayerShortcuts", () => {
  it("does nothing and never preventDefaults while the player is inactive", () => {
    const handlers = makeHandlers();
    renderHook(() => usePlayerShortcuts(handlers, false));

    // The provider is mounted at the auth-guard level, so an inactive player
    // must leave native Space/arrow behavior (scrolling) untouched — this is
    // the ADR-049 regression guard.
    const events = [" ", "k", "ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "m", "f", "p", "s", "Escape"].map(press);

    expect(handlers.togglePlay).not.toHaveBeenCalled();
    expect(handlers.seekBy).not.toHaveBeenCalled();
    expect(handlers.changeVolume).not.toHaveBeenCalled();
    expect(handlers.toggleMute).not.toHaveBeenCalled();
    expect(handlers.toggleFullscreen).not.toHaveBeenCalled();
    expect(handlers.togglePip).not.toHaveBeenCalled();
    expect(handlers.closeOverlays).not.toHaveBeenCalled();
    for (const event of events) {
      expect(event.defaultPrevented).toBe(false);
    }
  });

  it("drives playback when the player is active and prevents default for Space/arrows", () => {
    const handlers = makeHandlers();
    renderHook(() => usePlayerShortcuts(handlers, true));

    const space = press(" ");
    expect(space.defaultPrevented).toBe(true);
    expect(handlers.togglePlay).toHaveBeenCalledTimes(1);

    const k = press("k");
    expect(k.defaultPrevented).toBe(true);
    expect(handlers.togglePlay).toHaveBeenCalledTimes(2);

    const right = press("ArrowRight");
    expect(right.defaultPrevented).toBe(true);
    expect(handlers.seekBy).toHaveBeenCalledWith(10);

    const left = press("ArrowLeft");
    expect(left.defaultPrevented).toBe(true);
    expect(handlers.seekBy).toHaveBeenCalledWith(-10);

    const up = press("ArrowUp");
    expect(up.defaultPrevented).toBe(true);
    expect(handlers.changeVolume).toHaveBeenCalledWith(5);

    const down = press("ArrowDown");
    expect(down.defaultPrevented).toBe(true);
    expect(handlers.changeVolume).toHaveBeenCalledWith(-5);

    press("m");
    expect(handlers.toggleMute).toHaveBeenCalledTimes(1);
    press("f");
    expect(handlers.toggleFullscreen).toHaveBeenCalledTimes(1);
    press("p");
    expect(handlers.togglePip).toHaveBeenCalledTimes(1);
    press("s");
    expect(handlers.skip).toHaveBeenCalledTimes(1);
    press("Escape");
    expect(handlers.closeOverlays).toHaveBeenCalledTimes(1);
  });

  it("reacts to the active flag flipping at runtime", () => {
    const handlers = makeHandlers();
    const { rerender } = renderHook(({ active }: { active: boolean }) => usePlayerShortcuts(handlers, active), {
      initialProps: { active: false },
    });

    press(" ");
    expect(handlers.togglePlay).not.toHaveBeenCalled();

    rerender({ active: true });
    const event = press(" ");
    expect(event.defaultPrevented).toBe(true);
    expect(handlers.togglePlay).toHaveBeenCalledTimes(1);

    rerender({ active: false });
    press(" ");
    expect(handlers.togglePlay).toHaveBeenCalledTimes(1);
  });

  it("ignores keys while an interactive control has focus (native behavior wins)", () => {
    const handlers = makeHandlers();
    renderHook(() => usePlayerShortcuts(handlers, true));

    const button = document.createElement("button");
    document.body.appendChild(button);
    button.focus();
    try {
      const event = new KeyboardEvent("keydown", { key: " ", cancelable: true, bubbles: true });
      button.dispatchEvent(event);
      expect(event.defaultPrevented).toBe(false);
      expect(handlers.togglePlay).not.toHaveBeenCalled();
    } finally {
      button.remove();
    }
  });
});
